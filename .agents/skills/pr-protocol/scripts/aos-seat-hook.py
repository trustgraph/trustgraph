#!/usr/bin/env python3
"""aos-seat-hook.py — the fleet's optional Claude Code hook: per-role compaction limits under T3.

Usage: aos-seat-hook.py <skill|expansion|stop|pre-compact|session-compact>
       (the hook input JSON on stdin)

Opt-in: a repo wires it in .claude/settings.json (pr-protocol references/install.md).
It acts only in a T3 session ($T3CODE_THREAD_ID set): a seat compacts by sending
`/compact` to its own T3 thread, and with no T3 it has no way to, so the harness's
own auto-compaction does the work. It also skips subagents. It fails open: on any
error it prints nothing and exits 0.

- skill (PostToolUse, matcher Skill) / expansion (UserPromptExpansion, a typed
  `/pr-x`): a role skill (one with `aos-compact-at`) sets the seat's role and limits.
- stop: read the context size. Past `aos-compact-at`: a notice that says how to
  compact (again after 50k more). Past `aos-compact-max`: a notice at every stop;
  with AOS_AUTO_COMPACT="on" in the fleet config, the hook queues `/compact` itself, once.
- pre-compact: summary instructions. session-compact: clear the notice, point at the handoff.
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import aos_seats as seats  # noqa: E402

# Wired by an older settings file: accepted, and do nothing.
RETIRED = {"prompt", "record", "subagent-stop"}
STOP_RETRIES = 5
HANDOFF_MARK = "over-compact-at"  # the implementer's hand-off stop line (pr-implementer, "Context")


def emit(event: str, text: str) -> None:
    print(json.dumps({"hookSpecificOutput": {"hookEventName": event, "additionalContext": text}}))


def set_role(inp: dict, path: Path, skill: str) -> None:
    points = seats.compact_points(skill)
    if not points:
        return  # a support skill (pr-protocol, pr-status) or any other skill: the role stays
    with seats.locked(path):
        rec = seats.load(path)
        rec.update(session=inp.get("session_id"), thread=os.environ["T3CODE_THREAD_ID"],
                   role=skill.split(":")[-1].strip().lstrip("/"), compactAt=points[0], maxAt=points[1])  # fmt: skip
        if inp.get("cwd"):
            rec["cwd"] = inp["cwd"]
        seats.save(path, rec)
    seats.prune(path.parent)


def on_skill(inp: dict, path: Path) -> None:
    set_role(inp, path, str((inp.get("tool_input") or {}).get("skill") or ""))


def on_expansion(inp: dict, path: Path) -> None:
    if inp.get("expansion_type") in (None, "slash_command"):
        set_role(inp, path, str(inp.get("command_name") or ""))


def read_size(transcript: Path) -> int | None:
    """The context size, read again for up to a second while the turn's line is not written yet."""
    for i in range(STOP_RETRIES + 1):
        ctx = seats.context_size(transcript)
        if ctx is not None or i == STOP_RETRIES:
            return ctx
        time.sleep(0.2)
    return None


def send_compact(thread: str, command: str) -> bool:
    try:
        out = subprocess.run(["t3", "thread", "send", thread, command], capture_output=True, text=True, timeout=10)
        return out.returncode == 0
    except (OSError, subprocess.TimeoutExpired):
        return False


def on_stop(inp: dict, path: Path) -> None:
    if inp.get("stop_hook_active"):
        return  # this stop follows our own notice: let the turn end
    if not path.exists():
        return  # no role skill loaded in this session
    # Stop can fire before the turn's last line is written, and a first turn has no earlier one.
    ctx = read_size(Path(inp.get("transcript_path") or ""))
    if ctx is None:
        return
    with seats.locked(path):
        rec = seats.load(path)
        if not rec.get("compactAt"):
            return
        rec["context"] = ctx
        if rec.get("postCompact") == "next-stop":
            rec["postCompact"] = ctx  # the first stop after a compaction: the size the summary left
        rec.setdefault("maxAt", int(rec["compactAt"] * seats.MAX_FACTOR))  # a record from an older hook
        rec["thread"] = os.environ["T3CODE_THREAD_ID"]
        level = seats.nudge_level(rec, ctx)
        # Once per crossing, and only after real growth since the last compaction: a summary that is itself past
        # the max must not start a loop of compactions.
        step = max(1, min(seats.RENUDGE_TOKENS, rec["maxAt"] - rec["compactAt"]))
        grown = not isinstance(rec.get("postCompact"), int) or ctx >= rec["postCompact"] + step
        # An implementer whose last message carries its hand-off stop line (`context=<n>k over-compact-at`) is done:
        # its next round goes to a fresh seat, so a compaction would be wasted. Another role may quote that line.
        handed_off = rec.get("role") == "pr-implementer" and HANDOFF_MARK in str(
            inp.get("last_assistant_message") or ""
        )
        send = (level == "max" and grown and not handed_off and not rec.get("autoQueued")
                and seats.auto_compact(seats.config()))  # fmt: skip
        if send:
            rec["autoQueued"] = ctx  # once per crossing: session-compact clears it
        seats.save(path, rec)
    if not level:
        return
    queued = send and send_compact(rec["thread"], seats.compact_command(rec, ctx))
    if send:
        with seats.locked(path):
            r = seats.load(path)
            if queued:
                r["autoCompacts"] = r.get("autoCompacts", 0) + 1
            else:
                r.pop("autoQueued", None)  # the send failed: try again at the next stop
            seats.save(path, r)
    emit("Stop", seats.nudge_text(rec, ctx, level, queued=queued))


def on_pre_compact(inp: dict, path: Path) -> None:
    rec = seats.load(path)
    if not rec.get("role"):
        return
    print(f"Keep in the summary: your role ({rec['role']}), every PR, issue and T3 thread id, "
          "your handoff or state file path, and your next step.")  # fmt: skip


def on_session_compact(inp: dict, path: Path) -> None:
    if not path.exists():
        return
    with seats.locked(path):
        rec = seats.load(path)
        if not rec.get("role"):
            return
        rec.pop("nudged", None)
        rec.pop("autoQueued", None)
        rec["compactions"] = rec.get("compactions", 0) + 1
        # The compaction's boundary line (its postTokens) is written only after this hook returns: the next stop
        # records the size after the compaction.
        rec["postCompact"] = "next-stop"
        seats.save(path, rec)
    emit("SessionStart", f"You were compacted ({rec['role']}). Read your handoff or state file first, "
         "then go on from its next step.")  # fmt: skip


HANDLERS = {
    "skill": on_skill,
    "expansion": on_expansion,
    "stop": on_stop,
    "pre-compact": on_pre_compact,
    "session-compact": on_session_compact,
}


def main() -> int:
    event = sys.argv[1] if len(sys.argv) == 2 else ""
    if event in RETIRED:
        return 0
    if event not in HANDLERS:
        print(f"usage: aos-seat-hook.py <{'|'.join(HANDLERS)}>", file=sys.stderr)
        return 2
    if not os.environ.get("T3CODE_THREAD_ID"):
        return 0  # not a T3 session: no way to compact, so no notice
    try:
        inp = json.load(sys.stdin)
        if inp.get("agent_id"):
            return 0  # a subagent's events are not the seat's
        HANDLERS[event](inp, seats.record_path(str(inp.get("session_id") or "")))
    except Exception:  # noqa: BLE001 — the hook fails open, always
        return 0
    return 0


if __name__ == "__main__":
    sys.exit(main())
