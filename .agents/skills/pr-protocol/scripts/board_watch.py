"""board_watch.py — `board.py watch`: the director's clock, with no model.

The director arms it as a background command. It polls the same reads as
`board.py sweep` and exits when the board changes in a way the director acts
on, so the exit wakes the director. A quiet board costs no model tokens.

    board.py watch [--poll S] [--max-m M] [--settle S] [--thread ID]
    board.py watch --status          WATCH-RUNNING|… or WATCH-NONE
    board.py watch --takeover        stop the running watch, then watch
    board.py watch --rebase          the running watch takes a new baseline
                                     within seconds (WATCH-REBASED), or WATCH-NONE

Lines (stdout is the only channel a background command's caller hears):

    WATCH-ARMED|poll_s=<s>|max_m=<m>|baseline=<n>   the first reading, kept as the baseline
    WATCH-CHANGE|<n>                                then `+<line>` per new line, `EVENT|…`
                                                    per new act, `-<line>` per line gone
    WATCH-HEARTBEAT|<minutes>                       no change for --max-m minutes
    WATCH-ERROR|<what>                              a failed read (the watch carries on)
    WATCH-CLAIM|<thread>                            a newer director claim stands: stop
    WATCH-BUSY|pid=<p>|session=<s>                  another watch runs (exit 4)
    WATCH-STOPPED|signal=<n>                        killed (a takeover, a timeout)
    WATCH-REBASED / WATCH-NONE                      --rebase: done, or no watch runs

Exit 0: a change or a heartbeat. 3: two failed polls in a row. 4: busy.
5: claim lost. 6: stopped by a signal.

What counts as a change (the fingerprint). An act newer than the director's
last `ack`, other than its own and other than `register`, `directive` and
`director-claim` (the sweep's table acts on none of them), always counts.
Otherwise a line that was not in the first reading counts, after the clock
fields are stripped: the BOARD line (rotate, director, open boards), each
LANE's seat and status (not its queue counts, which the director's own labels
move), each QUEUE-LOW lane (not its count), UNLANED and NEW issue numbers, ORPHAN (young, or due at 30 minutes),
STALL (and REVIEW past 90 minutes), COLLIDE pairs, and the merge turn (with
`stale`). FLAG lines never count: a lane owns them, and one that ages into a
STALL shows up as a new STALL line. A line that goes away does not count by
itself; it is printed beside a change as context.

The watch keeps its own pr-sweep state (`pr-sweep-watch.state`), so it never
uses up a one-tick transition the director's sweep must see. It shares the
first-seen clocks (`state-clocks.json`) with the sweep. It never acks.

It beats the board for the director (the heartbeat line in the body) only
while the director has touched the board within --max-m + 15 minutes
(`sweep`, `ack` and `heartbeat` stamp `board/director-alive`), the claim on
the board is this thread's, and the last beat is --beat-m minutes old. So a
dead director goes stale on the board within about an hour, while its watch
runs on.

With a project board (`AOS_PROJECT`), each poll also runs `aos-project.py
sync` once the last sync is AOS_BOARD_SYNC_M minutes old (4). The sync never
wakes the director; a failed one prints `WATCH-ERROR|board-sync|…` and the
watch carries on.

Env: AOS_AGENT (the director's signature: its own acts never wake it),
T3CODE_THREAD_ID (--thread default), CLAUDE_CODE_SESSION_ID (recorded in the
lock), AOS_PROJECT_PY (a stub for aos-project.py; tests), and board.py's.
"""

from __future__ import annotations

import argparse
import fcntl
import json
import os
import signal
import subprocess
import sys
import time
from pathlib import Path
from typing import Callable

from board_core import HERE, PROJECT, home, iso, load_state, minutes_since, now, parse_iso, save_state

QUIET_ACTS = {"register", "directive", "director-claim"}
ORPHAN_DUE_M = 30
REVIEW_LONG_M = 90


def normalize(line: str) -> str | None:
    """A sweep line without its clock fields, or None when it never counts."""
    parts = line.split("|")
    kind = parts[0]
    if kind == "BOARD":
        if len(parts) < 2 or parts[1] == "none":
            return "BOARD|none"
        keep = [p for p in parts[2:] if p.split("=", 1)[0] in ("rotate", "director", "thread", "open_boards")]
        return "|".join(["BOARD", parts[1], *keep])
    if kind == "LANE":
        keep = [p for p in parts[2:] if p.split("=", 1)[0] not in ("in_flight", "queued")]
        return "|".join(["LANE", parts[1], *keep])
    if kind in ("UNLANED", "NEW", "QUEUE-LOW"):
        return f"{kind}|{parts[1]}"
    if kind == "ORPHAN":
        age = _field(parts, "age_m")
        return f"ORPHAN|{parts[1]}|{'due' if age is not None and age >= ORPHAN_DUE_M else 'young'}"
    if kind == "STALL":
        keep = [p for p in parts[1:] if not p.startswith(("flag_age_m=", "idle_m="))]
        age = _field(parts, "flag_age_m")
        if len(parts) > 2 and parts[2] == "REVIEW" and age is not None and age >= REVIEW_LONG_M:
            keep.append("long")
        return "|".join(["STALL", *keep])
    if kind == "COLLIDE":
        return "|".join(parts[:3])
    if kind == "MERGE-TURN":
        return "|".join(p for p in parts if not p.startswith("age_m="))
    return None


def _field(parts: list[str], name: str) -> int | None:
    for p in parts:
        if p.startswith(name + "="):
            try:
                return int(p.split("=", 1)[1])
            except ValueError:
                return None
    return None


def fingerprint(lines: list[str], own_agent: str) -> tuple[set[str], list[str]]:
    """The persistent lines (normalized) and the act headers that wake."""
    persistent: set[str] = set()
    events: list[str] = []
    for line in lines:
        if line.startswith("EVENT|"):
            parts = line.split("|")
            # A signature holds `|` itself: the agent is the rest of the line.
            agent = line.split("|agent=", 1)[1] if "|agent=" in line else ""
            if len(parts) > 2 and parts[2] not in QUIET_ACTS and not (own_agent and agent == own_agent):
                events.append(line)
            continue
        norm = normalize(line)
        if norm is not None:
            persistent.add(norm)
    return persistent, events


def board_fields(lines: list[str]) -> dict[str, str]:
    first = next((ln for ln in lines if ln.startswith("BOARD|")), "BOARD|none")
    return dict(p.split("=", 1) for p in first.split("|")[2:] if "=" in p)


# ── the lock: one watch per machine ──────────────────────────────────────────


def _lock_paths() -> tuple[Path, Path]:
    d = home() / "board"
    return d / "watch.lock", d / "watch.json"


def _try_lock():
    path, _ = _lock_paths()
    f = open(path, "a+")
    try:
        fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except OSError:
        f.close()
        return None
    return f


def _holder() -> dict:
    _, info = _lock_paths()
    try:
        return json.loads(info.read_text())
    except (OSError, json.JSONDecodeError):
        return {}


def _holder_line(prefix: str, h: dict) -> str:
    return f"{prefix}|pid={h.get('pid', '?')}|session={h.get('session', '?')}|thread={h.get('thread', '?')}|started={h.get('started', '?')}"


def _rebase_path() -> Path:
    return home() / "board" / "watch-rebase"


def rebase() -> int:
    # A watch holds the lock for its life; a `--status` probe only for an
    # instant. So the lock free even once means no watch runs.
    for _ in range(5):
        f = _try_lock()
        if f is not None:
            f.close()
            print("WATCH-NONE")
            return 0
        time.sleep(0.1)
    _rebase_path().write_text(f"{time.time()}\n")
    print(_holder_line("WATCH-REBASED", _holder()))
    return 0


def _rebase_asked(since: float) -> bool:
    try:
        return float(_rebase_path().read_text().strip()) > since
    except (OSError, ValueError):
        return False


def _sleep(seconds: float, since: float) -> None:
    """Sleep, but wake early when the director asks for a rebase."""
    end = time.monotonic() + seconds
    while True:
        left = end - time.monotonic()
        if left <= 0 or _rebase_asked(since):
            return
        time.sleep(min(5.0, left))


def status() -> int:
    f = _try_lock()
    if f is not None:
        f.close()
        print("WATCH-NONE")
        return 0
    print(_holder_line("WATCH-RUNNING", _holder()))
    return 0


def _take(takeover: bool):
    for _ in range(5):  # a `--status` probe holds the lock for an instant
        f = _try_lock()
        if f is not None:
            return f
        time.sleep(0.1)
    if not takeover:
        return None
    pid = _holder().get("pid")
    if isinstance(pid, int) and pid != os.getpid():
        try:
            os.kill(pid, signal.SIGTERM)
        except ProcessLookupError:
            pass
    for _ in range(50):
        time.sleep(0.2)
        f = _try_lock()
        if f is not None:
            return f
    return None


# ── the loop ─────────────────────────────────────────────────────────────────


def board_sync() -> None:
    """Keep the project board current: `aos-project.py sync`, at most once per
    AOS_BOARD_SYNC_M minutes. The stamp is written first, so a sync that fails
    waits its turn too, never a retry each poll."""
    if not PROJECT:
        return
    stamp = home() / "board" / "project-synced"
    try:
        last = stamp.read_text().strip()
        if minutes_since(last) < float(os.environ.get("AOS_BOARD_SYNC_M", "4")):
            return
    except (OSError, ValueError):
        pass
    stamp.write_text(iso(now()) + "\n")
    script = os.environ.get("AOS_PROJECT_PY") or str(HERE / "aos-project.py")
    try:
        proc = subprocess.run([script, "sync"], capture_output=True, text=True, timeout=300)
    except (OSError, subprocess.TimeoutExpired) as exc:
        print(f"WATCH-ERROR|board-sync|{type(exc).__name__}: {exc}", flush=True)
        return
    if proc.returncode != 0:
        said = (proc.stdout.strip().splitlines() or proc.stderr.strip().splitlines() or ["no output"])[-1]
        print(f"WATCH-ERROR|board-sync|exit {proc.returncode}|{said[:200]}", flush=True)


def director_fresh(max_m: float) -> bool:
    p = home() / "board" / "director-alive"
    try:
        at = p.read_text().strip()
        parse_iso(at)
    except (OSError, ValueError):
        return False
    return minutes_since(at) <= max_m + 15


def _forget() -> None:
    _, info = _lock_paths()
    try:
        if _holder().get("pid") == os.getpid():
            info.unlink()
    except OSError:
        pass


def _stopped(signum, _frame):
    try:
        print(f"WATCH-STOPPED|signal={signum}", flush=True)
    finally:
        _forget()
        os._exit(6)


def report(added: list[str], events: list[str], gone: list[str]) -> int:
    print(f"WATCH-CHANGE|{len(added) + len(events)}")
    for line in events:
        print(line)
    for line in added:
        print(f"+{line}")
    for line in gone:
        print(f"-{line}")
    sys.stdout.flush()
    return 0


def watch(
    args,
    collect: Callable[..., tuple[list[str], list[str], dict | None]],
    beat: Callable[[], None],
) -> int:
    if args.status:
        return status()
    if args.rebase:
        return rebase()
    lock = _take(args.takeover)
    if lock is None:
        print(_holder_line("WATCH-BUSY", _holder()))
        return 4
    _, info = _lock_paths()
    thread = args.thread or os.environ.get("T3CODE_THREAD_ID", "")
    info.write_text(
        json.dumps(
            {
                "pid": os.getpid(),
                "session": os.environ.get("CLAUDE_CODE_SESSION_ID", "none"),
                "thread": thread or "none",
                "started": iso(now()),
            }
        )
    )
    signal.signal(signal.SIGTERM, _stopped)
    signal.signal(signal.SIGHUP, _stopped)
    try:
        return _loop(args, collect, beat, thread)
    finally:
        _forget()


def _loop(args, collect, beat, thread: str) -> int:
    own = os.environ.get("AOS_AGENT", "")
    sweep_state = str(home() / "board" / "pr-sweep-watch.state")
    wst = load_state("watch")
    baseline: set[str] | None = None
    based_at = time.time()
    errors = 0
    polls = 0
    start = time.monotonic()
    pending: tuple[list[str], list[str], list[str]] | None = None

    while True:
        polls += 1
        if baseline is not None and _rebase_asked(based_at):
            # Mark the request seen now, so a failed reading below cannot
            # turn the early-wake sleep into a tight loop.
            baseline, pending, based_at = None, None, time.time()
        cst = {"last_id": load_state("director").get("last_id", 0), "collision_cache": wst.get("collision_cache")}
        try:
            lines, problems, _b = collect("watch", cst, sweep_state, collisions_seen=False)
        except Exception as exc:  # noqa: BLE001 — a dead instrument is news, never a crash
            lines, problems = [], [f"{type(exc).__name__}: {exc}"]
        if cst.get("collision_cache") != wst.get("collision_cache"):
            wst["collision_cache"] = cst.get("collision_cache")
            save_state("watch", wst)
        if problems:
            errors += 1
            for p in problems:
                print(f"WATCH-ERROR|{p}", flush=True)
            if pending:
                return report(*pending)
            if errors >= 2:
                return 3
        else:
            errors = 0
            fields = board_fields(lines)
            claim = fields.get("thread", "none")
            if thread and claim not in ("none", thread):
                print(f"WATCH-CLAIM|{claim}", flush=True)
                return 5
            hb = fields.get("heartbeat_m", "none")
            if thread and claim == thread and director_fresh(args.max_m) and (hb == "none" or int(hb) >= args.beat_m):
                try:
                    beat()
                except Exception as exc:  # noqa: BLE001
                    print(f"WATCH-ERROR|heartbeat|{exc}", flush=True)
            board_sync()
            persistent, events = fingerprint(lines, own)
            if baseline is None:
                first = polls == 1
                baseline, based_at = persistent, time.time()
                if first:
                    print(f"WATCH-ARMED|poll_s={args.poll}|max_m={args.max_m}|baseline={len(baseline)}", flush=True)
            added = sorted(persistent - baseline)
            gone = sorted(baseline - persistent)
            if added or events:
                if pending or args.settle <= 0:
                    return report(added, events, gone)
                # Settle: one more reading, so a burst of changes is one wake.
                pending = (added, events, gone)
                _sleep(args.settle, based_at)
                continue
            # The settled reading came back clean (the director acked, or it
            # rebased): what started the settle no longer stands.
            pending = None
        if time.monotonic() - start >= args.max_m * 60 or (args.max_polls and polls >= args.max_polls):
            print(f"WATCH-HEARTBEAT|{round((time.monotonic() - start) / 60)}", flush=True)
            return 0
        _sleep(args.poll, based_at)


def add_parser(sub) -> None:
    s = sub.add_parser("watch", help="the director's clock: exit on a board change")
    s.add_argument("--poll", type=float, default=240, help="seconds between readings (default 240)")
    s.add_argument("--max-m", type=float, default=45, help="exit WATCH-HEARTBEAT after this many quiet minutes (45)")
    s.add_argument("--settle", type=float, default=60, help="seconds to wait for a second reading after a change (60)")
    s.add_argument("--beat-m", type=float, default=10, help="beat the board when its heartbeat is this old (10)")
    s.add_argument("--thread", default="", help="this director's T3 thread (default $T3CODE_THREAD_ID)")
    s.add_argument("--status", action="store_true", help="print WATCH-RUNNING or WATCH-NONE, and exit")
    s.add_argument("--takeover", action="store_true", help="stop a running watch first (Resume)")
    s.add_argument("--rebase", action="store_true", help="ask the running watch for a new baseline, and exit")
    s.add_argument("--max-polls", type=int, default=0, help=argparse.SUPPRESS)
