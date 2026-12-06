"""board_turn.py — `board.py merge-turn`: one merger at a time across lanes.

`board.py` keeps the verb's name and its exit-code contract; this module holds
the turn file, the queue and the take, wait and release logic.
"""

from __future__ import annotations

import json
import os
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from board_core import (  # noqa: E402 — after the path insert: -I and -P drop the script directory
    gh_json,
    home,
    land_line,
    land_path,
    land_state,
    iso,
    locked,
    main_red_line,
    minutes_since,
    now,
    parse_iso,
    queue_lines,
    read_land,
    read_main_red,
    read_queue,
    read_turn,
    save_queue,
    turn_line,
    write_atomic,
)


def turn_landed_m(cur: dict) -> int | None:
    """Minutes since the last of the turn's PRs merged or closed, or None while
    one is still open (or the turn names none). The holder's thread may have
    settled on that merge and taken its release with it."""
    prs = cur.get("prs") or []
    if not prs:
        return None
    newest = None
    for n in prs:
        row = gh_json("pr", "view", str(n), "--json", "state,closedAt")
        if row.get("state") == "OPEN":
            return None
        # A merge sets closedAt too. No time on a closed PR: count it as just now.
        at = parse_iso(row["closedAt"]) if row.get("closedAt") else now()
        newest = at if newest is None or at > newest else newest
    return int((now() - newest).total_seconds() // 60)


def turn_free(cur: dict | None) -> bool:
    """A held turn frees when it is stale, or AOS_MERGE_TURN_GRACE_M minutes
    after the last PR it names merged or closed, with no renewal in that time.
    The grace runs from the last merge, never from the last renewal: a land
    slower than the grace (a bring-forward, a gate) leaves the merger a full
    grace after it to renew with its next PR. A dead holder's turn still frees
    in minutes, not at the stale timeout. A turn passed to the queue's head
    frees AOS_MERGE_TURN_TAKE_M minutes after the pass when the head never
    took it, so a dead head holds the other lanes minutes, not the stale
    timeout. The head's take renews the turn, which clears the mark. A turn
    whose land run died frees AOS_LAND_DEAD_M minutes after its last beat
    and its last renewal (#47). Short of the stale limit, a turn whose land
    run is live never frees (#58): a take under it costs the holder's PR a
    refresh. The stale limit stays the backstop: a land run renews the turn
    at its start and before its merge, so only a hung run reaches it."""
    if not cur:
        return True
    age = minutes_since(cur["at"])
    if age >= int(os.environ.get("AOS_MERGE_TURN_M", "120")):
        return True
    rec = read_land(cur["lane"])
    if land_state(rec) == "live":
        return False
    if cur.get("passed") and age >= int(os.environ.get("AOS_MERGE_TURN_TAKE_M", "10")):
        return True
    # #47: the holder's land run died (its thread settled and took the
    # process with it) and nobody renewed since. Free it; a merger that is
    # still alive gets MERGE-TURN|lost at its next renewal and merges nothing.
    dead_m = int(os.environ.get("AOS_LAND_DEAD_M", "10"))
    if land_state(rec) == "dead" and minutes_since(rec["at"]) >= dead_m and age >= dead_m:
        return True
    grace = int(os.environ.get("AOS_MERGE_TURN_GRACE_M", "15"))
    if age < grace:
        return False
    landed = turn_landed_m(cur)
    return landed is not None and landed >= grace


def write_turn(lane: str, agent: str, thread: str, prs: list[int], passed: bool = False, p0: bool = False) -> None:
    """`passed` marks a turn handed to the queue's head and not yet taken. A
    seat on an older board.py ignores the key; its renewal drops it. `p0`
    marks a turn taken for a main-red fix: its renewals go on while main is
    marked red. `main-red clear` takes the flag off (#38)."""
    turn = {"lane": lane, "agent": agent, "thread": thread, "prs": prs, "at": iso(now())}
    if passed:
        turn["passed"] = True
    if p0:
        turn["p0"] = True
    write_atomic(home() / "board" / "merge-turn.json", json.dumps(turn))


def pass_turn(queue: list[dict]) -> str:
    """The turn is free: hand it to the request at the head of the queue. The
    head's next take (or wait poll) finds its own lane holding the turn and
    renews it. Returns the lane it went to, or "" when nobody waits. While
    main is marked red, only a --main-red-fix request takes it; flagged
    requests stand first in the queue, so the head is the only one to check."""
    path = home() / "board" / "merge-turn.json"
    if not queue or (read_main_red() and not queue[0].get("p0")):
        path.unlink(missing_ok=True)
        return ""
    head = queue.pop(0)
    land_path(head["lane"]).unlink(missing_ok=True)
    write_turn(
        head["lane"], head["agent"], head.get("thread", ""), head.get("prs", []), passed=True, p0=bool(head.get("p0"))
    )
    save_queue(queue)
    return head["lane"]


def _p0_slot(queue: list[dict]) -> int:
    """Where a main-red fix joins: after every flagged request, before every
    other one. Flagged requests keep first come first served among themselves."""
    return next((i for i, r in enumerate(queue) if not r.get("p0")), len(queue))


def enqueue(queue: list[dict], lane: str, me: str, prs: list[int], p0: bool = False) -> int:
    """Record a lane's request once: a repeat keeps its place, refreshes its
    time and adds its PRs. A request flagged `p0` (a main-red fix, #29) goes
    ahead of every unflagged one; a repeat that adds the flag moves up there.
    The flag never comes off on a repeat; `main-red clear` takes it off
    every request (#38). Returns the 1-based position."""
    req = next((r for r in queue if r["lane"] == lane), None)
    if req is None:
        req = {"lane": lane, "prs": prs}
        queue.insert(_p0_slot(queue) if p0 else len(queue), req)
    elif p0 and not req.get("p0"):
        queue.remove(req)
        queue.insert(_p0_slot(queue), req)
    req.update(
        agent=me,
        thread=os.environ.get("T3CODE_THREAD_ID", ""),
        at=iso(now()),
        prs=sorted(set(req.get("prs", [])) | set(prs)),
    )
    if p0:
        req["p0"] = True
    save_queue(queue)
    return queue.index(req) + 1


def settle() -> tuple[dict | None, list[dict], bool]:
    """Read the turn and the live queue; pass a free turn to the queue's head.
    Returns the turn, the queue, and whether the turn is free to take."""
    cur, queue = read_turn(), read_queue()
    free = turn_free(cur)
    # While main is marked red, a freed turn with no flagged head leaves no
    # turn file. When a flagged head stands there later, pass to it, so a
    # dead head's pass frees after AOS_MERGE_TURN_TAKE_M like any other.
    red_head = not cur and bool(queue) and bool(queue[0].get("p0")) and bool(read_main_red())
    if (cur and free and queue) or red_head:
        passed = pass_turn(queue)
        cur, queue, free = read_turn(), read_queue(), not passed
    return cur, queue, free


def requeue_holder(cur: dict, queue: list[dict], prs: list[int]) -> str:
    """While main is marked red, a turn taken without --main-red-fix must not
    wait out its grace or stale timeout in front of the fix (#38). Its lane
    goes back into the queue first among the unflagged requests (where a
    passed head stood before its pass, so it keeps its place), and the turn
    passes on: to a flagged head, or nobody. The lane gets it back in normal
    order once the mark is cleared. Returns the refusal line."""
    queue[:] = [r for r in queue if r["lane"] != cur["lane"]]
    req = {
        "lane": cur["lane"],
        "prs": sorted(set(cur.get("prs", [])) | set(prs)),
        "agent": cur["agent"],
        "thread": cur.get("thread", ""),
        "at": iso(now()),
    }
    queue.insert(_p0_slot(queue), req)
    save_queue(queue)
    to = pass_turn(queue)
    return f"MERGE-TURN|queued|head={to or 'none'}|queued={queue.index(req) + 1}|main=red"


def take_turn(args) -> tuple[int, str]:
    me = os.environ.get("AOS_AGENT", "unknown")
    prs = [int(x) for x in (args.prs or "").split(",") if x.strip().isdigit()]
    cur, queue, free = settle()
    if args.renew and not (cur and not free and cur["lane"] == args.lane):
        # A merger's renew between PRs: its lane no longer holds the turn.
        # Never take or queue in the merger's name; the merger stops.
        held = f"lane={cur['lane']}" if cur and not free else "free"
        return 1, f"MERGE-TURN|lost|lane={args.lane}|now={held}"
    # The flag stays on a lane's queued request until `main-red clear`, so a repeat without it still counts.
    mine = next((r for r in queue if r["lane"] == args.lane), None)
    p0 = bool(getattr(args, "main_red_fix", False)) or bool(mine and mine.get("p0"))
    # While main is marked red (#31), only a main-red fix lands: an unflagged
    # request reads busy or queued with |main=red, and a renewal of a turn
    # taken without the flag stops the merger before its next PR. That turn
    # does not stay held: its lane is queued again and the turn passes on (#38).
    red = bool(read_main_red()) and not p0
    if cur and not free and cur["lane"] == args.lane:
        if red and not cur.get("p0"):
            return 1, requeue_holder(cur, queue, prs)
        # A renewal by lane, whatever the signature: the merger renews its
        # coordinator's turn. Its PRs join the list, so the turn never frees
        # while its holder has PRs left to land.
        merged = sorted(set(cur.get("prs", [])) | set(prs))
        # The flag is for one batch (#38): the merger's --renew, the passed
        # head's first take, and any take while the mark is set keep it (more
        # PRs for the same fix); with no mark, the coordinator's new take for
        # a later batch, without the flag, drops it. `clear` strips the rest.
        keep = bool(cur.get("p0")) and (bool(args.renew) or bool(cur.get("passed")) or bool(read_main_red()))
        write_turn(cur["lane"], cur["agent"], cur.get("thread", ""), merged, p0=keep or p0)
        return 0, f"MERGE-TURN|taken|lane={args.lane}"
    tag = "|main=red" if red else ""
    if cur and not free:
        pos = enqueue(queue, args.lane, me, prs, p0)
        return 1, (
            f"MERGE-TURN|busy|lane={cur['lane']}|agent={cur['agent']}|age_m={minutes_since(cur['at'])}|queued={pos}"
            + tag
        )
    if queue or red:
        # A free turn with lanes waiting goes to the queue's head. Joining
        # first lets a main-red fix become the head ahead of unflagged lanes.
        pos = enqueue(queue, args.lane, me, prs, p0)
        if red:
            head = queue[0]["lane"] if queue[0].get("p0") else "none"
            return 1, f"MERGE-TURN|queued|head={head}|queued={pos}{tag}"
        if queue[0]["lane"] != args.lane:
            return 1, f"MERGE-TURN|queued|head={queue[0]['lane']}|queued={pos}"
        prs = queue.pop(0).get("prs", prs)
        save_queue(queue)
    # A fresh turn: a land record from the lane's last turn says nothing about this one.
    land_path(args.lane).unlink(missing_ok=True)
    write_turn(args.lane, me, os.environ.get("T3CODE_THREAD_ID", ""), prs, p0=p0)
    return 0, f"MERGE-TURN|taken|lane={args.lane}"


def holds_turn(cur: dict | None, lane: str) -> bool:
    """The lane holds the turn, or it was passed to the lane and not yet taken."""
    return bool(cur) and not turn_free(cur) and cur["lane"] == lane


def leave_queue(args) -> tuple[int, str]:
    """#48: a lane gives up its place in the queue (the director asked it to
    yield). A lane that holds the turn is refused: it releases, which passes
    the turn on. Stop the lane's `wait` first: its next poll queues it again,
    at the back."""
    cur, queue = read_turn(), read_queue()
    if holds_turn(cur, args.lane):
        return 1, f"MERGE-TURN|holding|lane={args.lane}|release first"
    if not any(r["lane"] == args.lane for r in queue):
        return 0, f"MERGE-TURN|not-queued|lane={args.lane}"
    save_queue([r for r in queue if r["lane"] != args.lane])
    return 0, f"MERGE-TURN|left|lane={args.lane}"


def yield_place(args) -> tuple[int, str]:
    """#48: move lane x to just after lane y in the queue, so a more urgent
    batch lands first. A running `wait` of x keeps its new place: a repeat
    request keeps its place. Flagged requests (--main-red-fix) stay ahead of
    unflagged ones: an unflagged x goes after every flagged request too, and
    a flagged x never goes behind an unflagged y (refused)."""
    cur, queue = read_turn(), read_queue()
    if args.lane == args.to:
        return 1, f"MERGE-TURN|refused|lane={args.lane}|to={args.to}|same lane"
    if holds_turn(cur, args.lane):
        return 1, f"MERGE-TURN|holding|lane={args.lane}|release first"
    me = next((r for r in queue if r["lane"] == args.lane), None)
    if me is None:
        return 1, f"MERGE-TURN|not-queued|lane={args.lane}"
    them = next((r for r in queue if r["lane"] == args.to), None)
    if them is None:
        return 1, f"MERGE-TURN|not-queued|lane={args.to}"
    if me.get("p0") and not them.get("p0"):
        return 1, f"MERGE-TURN|refused|lane={args.lane}|to={args.to}|a main-red fix stays ahead"
    queue.remove(me)
    at = queue.index(them) + 1
    if not me.get("p0"):
        at = max(at, _p0_slot(queue))
    queue.insert(at, me)
    save_queue(queue)
    return 0, f"MERGE-TURN|yielded|lane={args.lane}|to={args.to}|queued={at + 1}"


def land_beat(args) -> int:
    """#47: `pr-merge-land.sh --lane` says it is alive: at each step, every
    PR_MERGE_BEAT_S seconds between, and `--done <rc>` on its way out. A
    beat never fails a land: it prints nothing and exits 0 once written."""
    rec = {"lane": args.lane, "pr": args.prs or "", "step": args.step or "", "at": iso(now())}
    if args.done is not None:
        rec["done"] = args.done
    with locked():
        write_atomic(land_path(args.lane), json.dumps(rec))
    return 0


def merge_turn(args) -> int:
    """One merger at a time across lanes: two mergers racing bring-forwards
    on one main is what pr-merger's one-merger rule exists to stop. The turn
    belongs to its lane: any seat of that lane renews it (the merger, between
    PRs), only its taker or the director releases it. Other lanes queue,
    first come first served, and a freed turn passes to the queue's head. A
    request with --main-red-fix queues ahead of every unflagged one: a red
    main blocks every lane, and the lane holding the fix should not wait on
    them. It never takes a held turn from its holder. While the director's
    main-red mark is set (`main-red`), the turn goes only to a flagged
    request: see take_turn and pass_turn."""
    if args.op == "show":
        with locked():
            cur = read_turn()
            # `free=` is turn_free's answer (stale, the grace after the last
            # land, or a passed turn never taken): pr-merge-land.sh with no
            # --lane goes on only on `free` or `free=yes`, and only when no
            # MERGE-QUEUE|<n> line follows (show never settles, #4107).
            print(turn_line(cur) + (f"|free={'yes' if turn_free(cur) else 'no'}" if cur else ""))
            for line in queue_lines(read_queue()):
                print(line)
            # Last, so the lines above keep their places; printed only when set.
            mark = read_main_red()
            if mark:
                print(main_red_line(mark))
            # #47: the holder's land run, when one ran in this turn. Last, so the lines above keep their places.
            rec = read_land(cur["lane"]) if cur else None
            if rec:
                print(land_line(rec))
        return 0
    if args.op in ("take", "wait", "leave", "yield", "beat") and not args.lane:
        print(f"REFUSED|merge-turn {args.op} needs --lane")
        return 2
    if args.op == "yield" and not args.to:
        print("REFUSED|merge-turn yield needs --to")
        return 2
    if args.op == "release" and args.to:
        # #58: a release passes the turn to the queue's head only. It never
        # took --to, and a silent ignore handed the turn to the wrong lane.
        print(
            "REFUSED|merge-turn release takes no --to; run `yield --lane <y> --to <x>` first to put x ahead, then release"
        )
        return 2
    if args.op == "beat":
        return land_beat(args)
    if args.op in ("leave", "yield"):
        # No settle: a reorder never passes the turn. Exit 1 is a refusal.
        with locked():
            rc, line = (leave_queue if args.op == "leave" else yield_place)(args)
            print(line)
            for q in queue_lines(read_queue()):
                print(q)
        return rc
    if args.op == "take":
        with locked():
            rc, line = take_turn(args)
        print(line)
        return rc
    if args.op == "wait":
        # Wall-clock time, never now(): a wait measures real minutes.
        deadline = time.monotonic() + 60 * args.timeout_m
        while True:
            with locked():
                rc, line = take_turn(args)
            if rc == 0 or time.monotonic() >= deadline:
                print(line if rc == 0 else f"MERGE-TURN|timeout|{line}")
                return rc
            time.sleep(int(os.environ.get("AOS_MERGE_WAIT_POLL_S", "60")))
    with locked():
        # No settle here: a forced release frees the turn it names, never the
        # head's freshly passed one.
        cur, queue = read_turn(), read_queue()
        if not cur:
            print("MERGE-TURN|free")
            return 0
        if cur["agent"] != os.environ.get("AOS_AGENT", "unknown") and not args.force:
            print(f"MERGE-TURN|not-yours|agent={cur['agent']}")
            return 1
        # #58: a release under a live land run makes that run stop with
        # "turn lost" at its next renewal, and its PR needs a refresh. A dead
        # run frees the turn by itself (turn_free). A stale turn (a hung run
        # that still beats) is the one case `--force` releases.
        rec = read_land(cur["lane"])
        stale = minutes_since(cur["at"]) >= int(os.environ.get("AOS_MERGE_TURN_M", "120"))
        if land_state(rec) == "live" and not (args.force and stale):
            print(
                f"MERGE-TURN|land-live|lane={cur['lane']}|pr={rec.get('pr') or 'none'}"
                f"|step={rec.get('step') or 'none'}|beat_m={minutes_since(rec['at'])}|retry when it ends"
            )
            return 1
        to = pass_turn(queue)
        print(f"MERGE-TURN|released|lane={cur['lane']}" + (f"|to={to}" if to else ""))
        return 0


def main_red(args) -> int:
    """The director's mark that main is red (#31). One owner avoids
    conflicting calls: set and clear need AOS_SKILL=pr-director. `clear
    --force` is for a fleet with no live director (the board says
    director=none, or the director's seat is dead): a coordinator or the
    operator clears a mark left behind, once main's CI is green. `set` has no
    --force (#39). The mark never expires by itself; its line prints its age."""
    path = home() / "board" / "main-red.json"
    with locked():
        mark = read_main_red()
        if args.op == "show":
            print(main_red_line(mark) if mark else "MAIN-RED|clear")
            return 0
        if os.environ.get("AOS_SKILL") != "pr-director" and not (args.force and args.op == "clear"):
            # --force clears only (#39): this script never reads main's CI, so
            # a mark is set only by the director, who reads it.
            print(
                f"REFUSED|main-red {args.op} is the director's call (AOS_SKILL=pr-director); "
                "clear --force with no live director"
            )
            return 1
        if args.op == "set":
            if not mark:
                # The first set's time stays: re-setting never hides how long main has been red.
                mark = {"agent": os.environ.get("AOS_AGENT", "unknown"), "at": iso(now()), "note": args.note or ""}
                if args.issue:
                    mark["issue"] = args.issue
                write_atomic(path, json.dumps(mark))
            elif args.issue and mark.get("issue") != args.issue:
                # The red's issue can be filed after the mark (#61): a re-set names it, and the time stays.
                mark["issue"] = args.issue
                write_atomic(path, json.dumps(mark))
            print(main_red_line(mark))
            return 0
        # The flag lasts one red episode (#38): it comes off the held turn and
        # every queued request, so a lane that landed this fix is no fix lane
        # for the next mark, and its later batches never jump the queue. A
        # clear with no mark set strips too: main is green, so a flag set
        # before any mark has nothing left to fix.
        cur = read_turn()
        if cur and cur.pop("p0", None) is not None:
            write_atomic(home() / "board" / "merge-turn.json", json.dumps(cur))
        queue = read_queue()
        if any("p0" in r for r in queue):
            for r in queue:
                r.pop("p0", None)
            save_queue(queue)
        if not mark:
            print("MAIN-RED|clear")
            return 0
        path.unlink()
        # The queue runs in normal order again: a free turn passes to its head
        # now, so a dead head frees after AOS_MERGE_TURN_TAKE_M, not the stale timeout.
        to = pass_turn(read_queue()) if not read_turn() else ""
        print(f"MAIN-RED|cleared|agent={mark['agent']}|was_m={minutes_since(mark['at'])}" + (f"|to={to}" if to else ""))
        return 0


def add_parser(sub) -> None:
    r = sub.add_parser("main-red", help="the director's mark that main is red")
    r.add_argument("op", choices=["set", "clear", "show"])
    r.add_argument("--note", help="set: why main is red (a run, a PR)")
    r.add_argument("--issue", type=int, help="set: the issue that tracks the red; a PR that closes it is the fix (#61)")
    r.add_argument(
        "--force", action="store_true", help="clear without AOS_SKILL=pr-director (no live director); never set"
    )
    s = sub.add_parser("merge-turn")
    s.add_argument("op", choices=["take", "wait", "release", "show", "leave", "yield", "beat"])
    s.add_argument("--step", help="beat: the land step now running")
    s.add_argument("--done", type=int, help="beat: the land run ended with this exit code")
    s.add_argument("--lane")
    s.add_argument("--to", help="yield: the lane to move --lane behind in the queue")
    s.add_argument("--prs", help="comma-joined PR numbers this turn lands")
    s.add_argument("--force", action="store_true", help="release another seat's turn (a dead holder)")
    s.add_argument(
        "--renew",
        action="store_true",
        help="take: renew only; MERGE-TURN|lost when the lane no longer holds the turn (the merger)",
    )
    s.add_argument("--timeout-m", type=float, default=180, help="wait: give up after this many minutes")
    s.add_argument(
        "--main-red-fix",
        action="store_true",
        help="take/wait: this batch fixes a red main; queue ahead of every request without the flag",
    )
