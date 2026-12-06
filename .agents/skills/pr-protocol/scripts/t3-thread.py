#!/usr/bin/env python3
"""t3-thread.py — keep a T3 thread from settling mid-arc, and mark it done.

    t3-thread.py guard                 before a merge (pr-merge-land.sh runs it)
    t3-thread.py done [--no-report] <status>
                                       once, when the thread's arc is done
    t3-thread.py start                 when new work starts in the thread
    t3-thread.py unpinned <thread>     after a `T3|unpin` that `done` printed succeeds

A script cannot change a T3 thread; it can only read one (`t3 thread show`).
So each command prints action lines, and the agent runs each one, in order,
through its MCP tool (pr-protocol references/harness.md):

    T3|pin|<thread>            t3_thread_organize, action pin
    T3|unpin|<thread>          t3_thread_organize, action unpin
    T3|rename|<thread>|<title> t3_thread_update, action rename (the title is the rest of the line)
    T3|settle|<thread>         t3_thread_organize, action settle
    T3|send|<thread>|<text>    t3_thread_send (the text is the rest of the line)

Other lines: `GUARD|clear|<why>`, `GUARD|stop|<why>`, `DONE|<status>`,
`AFTER|unpin|<thread>|<what to do>`,
`REPORT|missing|<role>|<what to do>`, `REPORT|unfinished|<role>|<path>|<what to do>`,
`PRUNE|<summary>`, `WARN|prune: <why>`.

guard: T3 settles a thread when its last open linked PR merges, if the
project's `sidebarAutoSettleOnMerge` is on (T3's settings file). It checks
the thread that holds the PR links: a delegated child's parent. With the
setting off, or the thread pinned, it is clear. Otherwise
`AOS_SETTLE_GUARD` decides: `pin` prints `T3|pin`, records that the fleet
made the pin, and stops; `none` stops and says how to turn the setting off.

done: first, when `AOS_SKILL` is a role `AOS_SESSION_REPORTS` names and no
finished session report names this session or thread (aos-reports.py has),
it prints `REPORT|missing`, or `REPORT|unfinished` with the path and its
problems for a report that `check` refuses, and exits 1 with nothing else
printed: a settled thread cannot write its report. `--no-report` skips that check, for one case only:
the owner said to skip this report. With no `AOS_SKILL`, there is no role
to check: spell it on the call (`AOS_SKILL=pr-coordinator t3-thread.py done`). Then it prints
`DONE|<status>`, then runs the `AOS_DONE_PRUNE` command when set (one
`PRUNE|` line with its last output line; a failure prints one `WARN|` line
and never fails done), then a rename that adds `AOS_DONE_PREFIX`, an
unpin of a pin that guard recorded, then `AFTER|unpin`: once the unpin
succeeds, run `unpinned`. A failed unpin keeps the record, and a later
`done` that reads the thread as unpinned deletes it. Then `T3|send` to a live director, and
`T3|settle` when `AOS_DONE_SETTLE` is `yes`. Settle comes last: T3 applies it
at turn end.

start: prints a rename that takes `AOS_DONE_PREFIX` off the title.

unpinned: deletes the pin record guard wrote for <thread>. It prints nothing.

Outside T3 (`T3CODE_THREAD_ID` unset) every command prints nothing and exits 0.
Exit 0: clear, or done. Exit 1: guard stopped, or done found no session
report. Exit 2: usage, T3 or the report store could not be read, or a crash.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shlex
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import aos_env  # noqa: E402

DONE_PREFIX = "✅ "


def config() -> dict[str, str]:
    path = aos_env.env_file(HERE)
    return dict(aos_env.LINE.findall(path.read_text(encoding="utf-8")))


class Unreadable(Exception):
    pass


def show(thread: str) -> dict:
    try:
        out = subprocess.run(
            ["t3", "thread", "show", thread, "--json", "--messages", "0"],
            capture_output=True, text=True, timeout=30,
        )  # fmt: skip
    except (OSError, subprocess.TimeoutExpired) as exc:
        raise Unreadable(f"t3 thread show {thread}: {exc}") from exc
    if out.returncode != 0:
        raise Unreadable(f"t3 thread show {thread}: {out.stderr.strip() or out.stdout.strip()}")
    try:
        return json.loads(out.stdout)["thread"]
    except (ValueError, KeyError) as exc:
        raise Unreadable(f"t3 thread show {thread}: not thread JSON") from exc


def top(thread: dict) -> dict:
    """A delegated child's PRs link to its parent; a fork is a thread of its own."""
    seen = {thread["threadId"]}
    while (
        thread.get("relationshipToParent") == "subagent"
        and thread.get("parentThreadId")
        and thread["parentThreadId"] not in seen
    ):
        thread = show(thread["parentThreadId"])
        seen.add(thread["threadId"])
    return thread


def settles_on_merge(project: str) -> bool:
    home = Path(os.environ.get("T3CODE_HOME") or Path.home() / ".t3")
    path = home / "userdata" / "settings.json"
    try:
        settings = json.loads(path.read_text(encoding="utf-8"))
    except FileNotFoundError:
        settings = {}
    except ValueError as exc:
        raise Unreadable(f"{path}: {exc}") from exc
    override = (settings.get("projectSettingsOverrides") or {}).get(project) or {}
    value = override.get("sidebarAutoSettleOnMerge")
    # T3's own default, when nothing was ever saved, is on.
    return bool(settings.get("sidebarAutoSettleOnMerge", True) if value is None else value)


def pin_record(thread: str) -> Path:
    fleet = subprocess.run(
        [str(HERE / "aos-workspace.sh"), "fleet"], capture_output=True, text=True, check=True
    ).stdout.strip()
    return Path(fleet) / f"t3-pinned-{thread}"


def one_line(text: str) -> str:
    return " ".join(text.split())


def guard(cfg: dict[str, str], thread: dict) -> int:
    root = top(thread)
    if not settles_on_merge(root["projectId"]):
        print("GUARD|clear|T3 does not settle this project's threads on merge")
        return 0
    if root.get("pinned"):
        print(f"GUARD|clear|thread {root['threadId']} is pinned")
        return 0
    mode = cfg.get("AOS_SETTLE_GUARD", "none")
    if mode == "pin":
        pin_record(root["threadId"]).write_text("pinned by t3-thread.py guard\n", encoding="utf-8")
        print(f"T3|pin|{root['threadId']}")
        print("GUARD|stop|T3 settles this thread on merge: run the T3| line, then run the merge again")
        return 1
    print(
        f"GUARD|stop|T3 settles this thread on merge. Turn off auto-settle on merge for project "
        f"{root['projectId']} in T3, set AOS_SETTLE_GUARD=\"pin\" in .aos-pr-skills.env, or pass "
        f"--settle-ok to pr-merge-land.sh when this merge ends the arc"
    )
    return 1


def director(own: str) -> str | None:
    try:
        out = subprocess.run(
            [os.environ.get("AOS_BOARD_PY") or str(HERE / "board.py"), "show"],
            capture_output=True, text=True, timeout=60,
        ).stdout  # fmt: skip
    except (OSError, subprocess.TimeoutExpired):
        return None
    for line in out.splitlines():
        if line.startswith("BOARD|") and "|live=yes" in line:
            found = re.search(r"\|thread=([^|]+)", line)
            if found and found.group(1) not in ("", "none", own):
                return found.group(1)
    return None


def report_owed(cfg: dict[str, str], tid: str) -> list[str]:
    """The `REPORT|` lines when this role owes a session report, else none."""
    role = os.environ.get("AOS_SKILL", "")
    if not role or role not in cfg.get("AOS_SESSION_REPORTS", "").split():
        return []
    # This session's report, when the session is known: a report an earlier
    # sitting of the same thread wrote does not cover this one.
    sid = os.environ.get("CLAUDE_CODE_SESSION_ID")
    ask = [sys.executable, str(HERE / "aos-reports.py"), "has", *(["--session", sid] if sid else ["--thread", tid])]
    found = subprocess.run(ask, capture_output=True, text=True, timeout=60)
    if found.returncode not in (0, 1) or found.stderr.strip():
        raise Unreadable(f"aos-reports.py has: {found.stderr.strip()}")
    if found.returncode == 0:
        return []
    unfinished = [ln.split("|", 2)[1:] for ln in found.stdout.splitlines() if ln.startswith("UNFINISHED|")]
    if unfinished:
        return [
            f"REPORT|unfinished|{role}|{path}|finish it ({probs}), then run done again" for path, probs in unfinished
        ]
    return [f"REPORT|missing|{role}|write the session report (pr-session-report), then run done again"]


PRUNE_TIMEOUT = 600


def prune(command: str) -> str:
    """Run the worktree prune; one `PRUNE|` or `WARN|` line. A failure never fails done."""
    try:
        argv = [os.path.expanduser(a) for a in shlex.split(command)]
        out = subprocess.run(argv, capture_output=True, text=True, timeout=PRUNE_TIMEOUT)
    except (OSError, ValueError, subprocess.TimeoutExpired) as exc:
        return f"WARN|prune: {type(exc).__name__}: {one_line(str(exc))}"
    last = next((ln for ln in reversed(out.stdout.splitlines()) if ln.startswith("prune-worktrees")), "")
    if out.returncode != 0:
        why = (out.stderr.strip().splitlines() or out.stdout.strip().splitlines() or [""])[-1]
        return f"WARN|prune: exit {out.returncode}: {one_line(why)}"
    return f"PRUNE|{one_line(last or 'done')}"


def done(cfg: dict[str, str], thread: dict, status: str, check_report: bool = True) -> int:
    tid, title = thread["threadId"], thread.get("title") or ""
    if check_report and (owed := report_owed(cfg, tid)):
        print("\n".join(owed))
        return 1
    prefix = cfg.get("AOS_DONE_PREFIX", DONE_PREFIX)
    print(f"DONE|{status}")
    if command := cfg.get("AOS_DONE_PRUNE", "").strip():
        print(prune(command), flush=True)
    if prefix and not title.startswith(prefix):
        print(f"T3|rename|{tid}|{prefix}{title}")
    root = top(thread)
    record = pin_record(root["threadId"])
    if record.exists():
        # The record outlives a failed unpin: only `unpinned`, or a thread
        # that reads as unpinned (a later run), clears it.
        if root.get("pinned"):
            tid_root = root["threadId"]
            print(f"T3|unpin|{tid_root}")
            print(f"AFTER|unpin|{tid_root}|if the unpin succeeded, run t3-thread.py unpinned {tid_root}")
        else:
            record.unlink()
    if (boss := director(tid)) is not None:
        print(f"T3|send|{boss}|done: {title}: {status}")
    if cfg.get("AOS_DONE_SETTLE") == "yes":
        print(f"T3|settle|{tid}")
    return 0


def unpinned(thread: str) -> int:
    # The record is `t3-pinned-<thread>` in one directory: refuse only what
    # leaves it. Real ids hold `:` and `%` (`mcp:launch:<hex>`).
    if not thread or "/" in thread or "\0" in thread:
        print(f"t3-thread.py: unpinned: not a thread id: {thread!r}", file=sys.stderr)
        return 2
    pin_record(thread).unlink(missing_ok=True)
    return 0


def start(cfg: dict[str, str], thread: dict) -> int:
    prefix = cfg.get("AOS_DONE_PREFIX", DONE_PREFIX)
    title = thread.get("title") or ""
    if prefix and title.startswith(prefix):
        print(f"T3|rename|{thread['threadId']}|{title.removeprefix(prefix)}")
    return 0


def main() -> int:
    ap = argparse.ArgumentParser(prog="t3-thread.py", description=__doc__.splitlines()[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    sub.add_parser("guard")
    d = sub.add_parser("done")
    d.add_argument("--no-report", action="store_true", help="skip the session report check")
    d.add_argument("status")
    sub.add_parser("start")
    u = sub.add_parser("unpinned")
    u.add_argument("thread")
    args = ap.parse_args()
    own = os.environ.get("T3CODE_THREAD_ID")
    if not own:
        return 0
    cfg = config()
    try:
        if args.cmd == "unpinned":
            return unpinned(args.thread)
        thread = show(own)
        if args.cmd == "guard":
            return guard(cfg, thread)
        if args.cmd == "done":
            return done(cfg, thread, one_line(args.status), not args.no_report)
        return start(cfg, thread)
    except Unreadable as exc:
        print(f"t3-thread.py: cannot read T3: {exc}", file=sys.stderr)
        return 2
    except Exception as exc:  # exit 1 means "guard stopped", so a crash must not reach it
        print(f"t3-thread.py: {type(exc).__name__}: {exc}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
