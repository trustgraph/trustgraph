#!/usr/bin/env -S uv run --script
"""board.py — the active board: the director's channel to the lanes.

    board.py show [--plan]         BOARD line (and the Plan text)
    board.py sweep                 the director's tick table; ends MARK|<id>
    board.py candidates            triaged issues not yet scheduled, designs,
                                   BATCH hints and the OPEN issue count
    board.py offboard <n>...       keep issues or PRs off the board (the
                                   `off-board` label): the sweep skips them
    board.py inbox --lane <x>      a coordinator's tick; ends MARK|<id>
    board.py ack <id> [--lane <x>] mark board acts up to <id> read
    board.py open [--force]        open today's board; report and close the old one
    board.py plan --file <f>       replace the board body's Plan section
    board.py heartbeat             mark the director alive
    board.py report                print the open board's report so far
    board.py labels --lanes a,b    create the board labels (idempotent)
    board.py merge-turn take|wait|release|show --lane <x> [--prs a,b] [--force] [--renew] [--main-red-fix]
                                   the one merge turn this machine's lanes share:
                                   a take from the holder's lane renews it and adds
                                   its PRs; other lanes queue, first come first served,
                                   except that --main-red-fix queues ahead of the rest.
                                   take and wait exit 0 only with MERGE-TURN|taken;
                                   1 busy, queued, lost or timeout; 2 REFUSED or INSTRUMENT
    board.py merge-turn beat --lane <x> --prs <p> --step <s> [--done <rc>]
                                   pr-merge-land.sh's heartbeat (#47); `show` prints it
                                   as a LAND| line
    board.py merge-turn leave --lane <x>
                                   take the lane out of the queue (#48); prints the queue.
                                   0 left or not-queued; 1 holding (release first)
    board.py merge-turn yield --lane <x> --to <y>
                                   move lane x to just after lane y in the queue (#48).
                                   0 yielded; 1 holding, not-queued or refused
    board.py main-red set [--note <text>] [--issue <n>]|clear|show [--force]
                                   the director's mark that main is red: while set,
                                   the merge turn goes only to a --main-red-fix
                                   request; an unflagged take or wait reads busy or
                                   queued with |main=red. set and clear need
                                   AOS_SKILL=pr-director, or --force (no live director).
                                   --issue names the red's issue: pr-merge-land.sh
                                   lands a PR that closes it as the fix (#61)
    board.py close [<n>]           report and close a board (stop rule, stray board)
    board.py title director|coordinator --lane <x>|designer --issue <n>|adopter --pr <p>
                                   the title of a seat's thread: TITLE|mode=<m>|<title>
    board.py watch [--status|--takeover]
                                   the director's clock: a background poll that
                                   exits on a board change (board_watch.py)

Wire format (tags, labels, rotation, liveness): pr-protocol/references/active-board.md.

The board is one open issue labeled `active-board`. The pointer file
`<primary checkout>/.aos/active-board` holds its number, so a seat on this
machine finds it without a search. The forge label is the fallback: a seat on
another machine, or a pointer naming a closed board, searches for it and
rewrites the pointer.

`sweep` and `inbox` print every act newer than the last `ack`, so a tick that
dies before it acts sees the same acts again. Ack the MARK id as the tick's
last step.

Every line is pipe-delimited and starts with its kind. Exit 0 is an answer;
exit 2 is INSTRUMENT: a read failed or came back full, so silence on a kind
is not "none". A command that refuses exits 1.

Env: GH_REPO; AOS_AGENT (keys a coordinator's inbox state); AOS_BOARD_HOME
(the .aos directory; tests); AOS_PR_SWEEP_SH, AOS_COLLISION_SH (stubs);
AOS_DIRECTOR_STALE_M (30), AOS_STALL_REVIEW_M (30), AOS_STALL_FLAG_M (45),
AOS_QUEUE_LOW (2), AOS_MERGE_TURN_M (120), AOS_MERGE_TURN_GRACE_M (15),
AOS_MERGE_TURN_TAKE_M (10), AOS_MERGE_WAIT_POLL_S (60), AOS_LAND_STALE_M (3),
AOS_LAND_DEAD_M (10), AOS_LAND_IDLE_M (20).
"""

from __future__ import annotations

import argparse
import os
import re
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from board_core import (  # noqa: E402 — after the path insert: -I and -P drop the script directory
    COLLISION,
    DESIGN,
    FOLLOWUPS,
    HEARTBEAT,
    Instrument,
    KINDS,
    LABEL,
    NOT_AREA,
    NOT_CANDIDATE,
    NOT_NEW,
    OFF_BOARD,
    PLAN_HEAD,
    PRIORITIES,
    PR_SWEEP,
    THREAD_TITLES,
    QUIET_FLAGS,
    acts,
    area_of,
    board_line,
    by_priority,
    comments,
    find_board,
    gh,
    gh_json,
    home,
    iso,
    issue,
    lane_key,
    lane_labels,
    lane_of,
    load_state,
    local_date,
    locked,
    mark,
    minutes_since,
    now,
    open_issues,
    open_prs,
    parse_iso,
    plan_lanes,
    plan_of,
    pointer,
    previous_acts,
    previous_board,
    act_lines,
    print_act,
    priority,
    read_main_red,
    read_turn,
    read_land,
    land_state,
    roster,
    repo,
    run,
    save_state,
    taken_by,
    main_red_line,
    turn_line,
    write_atomic,
)
from board_turn import turn_free  # noqa: E402 — after the path insert


# ── commands ─────────────────────────────────────────────────────────────────


def cmd_show(args) -> int:
    b = find_board()
    if not b:
        print("BOARD|none")
        return 0
    print(board_line(b, acts(comments(b["number"]))))
    if args.plan:
        print(f"PLAN|{b['number']}")
        print(plan_of(b["body"]))
    return 0


def run_pr_sweep(
    st: dict, problems: list[str], sweep_state: str
) -> tuple[dict[str, list], dict[str, tuple[str, str]], bool]:
    """Non-quiet flags with their first-seen time, every PR's (flag, ready)
    pair, and whether the read held. On a failed read the previous clocks
    stand, so a flaky read cannot keep a stall from aging."""
    flags: dict[str, list] = {}
    every: dict[str, tuple[str, str]] = {}
    try:
        env = dict(os.environ, AOS_SWEEP_STATE=sweep_state)
        out = run(["bash", PR_SWEEP], env=env)
    except Instrument as exc:
        problems.append(f"pr-sweep|{exc}")
        return dict(st.get("flags", {})), {}, False
    ok = True
    for line in out.splitlines():
        if line.startswith("WATCH-ERROR primary-dirty-failed"):
            # primary-dirty.sh failed, not the forge read: the PR lines still
            # hold. The primary guard is the coordinator's (its own pr-sweep.sh
            # run prints the line), so the board drops it, as it drops PRIMARY|.
            continue
        if line.startswith("WATCH-ERROR"):
            problems.append(f"pr-sweep|{line}")
            ok = False
            continue
        parts = line.split("|")
        if len(parts) < 3 or parts[0] != "PR":
            continue
        ready = next((x.split("=", 1)[1] for x in parts if x.startswith("ready=")), "-")
        every[parts[1]] = (parts[2], ready)
        if parts[2] in QUIET_FLAGS:
            continue
        prev = st.get("flags", {}).get(parts[1])
        first = prev[1] if prev and prev[0] == parts[2] else iso(now())
        flags[parts[1]] = [parts[2], first]
    if not ok:
        return dict(st.get("flags", {})), every, False
    return flags, every, True


def merge_clocks(fresh: dict[str, dict]) -> dict[str, dict]:
    """The first-seen clocks (`flags`, `orphans`) live in one file that the
    director's sweep and its watch both update, so neither restarts a clock
    the other started. Keep the older time while a PR keeps the same flag;
    drop a PR the reading no longer shows. A kind left out of `fresh` (the
    flags after a failed pr-sweep read) keeps what the file holds."""
    with locked():
        old = load_state("clocks")
        out: dict[str, dict] = {k: v for k, v in old.items() if k not in fresh}
        for kind, rows in fresh.items():
            kept = {}
            for pr, val in rows.items():
                prev = old.get(kind, {}).get(pr)
                if kind == "flags":
                    kept[pr] = prev if prev and prev[0] == val[0] and prev[1] < val[1] else val
                else:
                    kept[pr] = prev if prev and prev < val else val
            out[kind] = kept
        save_state("clocks", out)
    return out


def collect(
    key: str, st: dict, sweep_state: str, collisions_seen: bool = True
) -> tuple[list[str], list[str], dict | None]:
    """The sweep's lines, its problems, and the board. `key` names the caller
    (`director` or `watch`): `st` is that caller's state, and `sweep_state`
    its own pr-sweep.sh state file, so one caller never uses up a one-tick
    transition (REOPENED) the other must see. `collisions_seen=False` prints
    every colliding pair each time (the watch fingerprints the whole set)."""
    out: list[str] = []
    b = find_board()
    if not b:
        return ["BOARD|none"], [], None
    n = b["number"]
    board_acts = acts(comments(n))
    all_acts = previous_acts(b) + board_acts
    out.append(board_line(b, board_acts))
    st.setdefault("last_id", 0)
    st["board"] = n
    clocks = load_state("clocks")
    if not clocks:
        # The clocks lived in the director's state before the watch shared them.
        old = st if key == "director" else load_state("director")
        clocks = {"flags": old.get("flags", {}), "orphans": old.get("orphans", {})}
    if key == "director":
        st.pop("flags", None)
        st.pop("orphans", None)
    issues = [i for i in open_issues() if OFF_BOARD not in i["names"]]
    every_pr = open_prs()
    taken = taken_by(every_pr)
    # The owner keeps an off-board PR: no line names it, but it still takes its issues.
    prs = [p for p in every_pr if OFF_BOARD not in p["names"]]
    off_board = {str(p["number"]) for p in every_pr if OFF_BOARD in p["names"]}
    lanes = roster(all_acts)
    problems: list[str] = []

    for a in all_acts:
        if a["id"] > st["last_id"] and a["action"] != "director-claim":
            out.extend(act_lines("EVENT", a))

    in_flight: dict[str, list[dict]] = {}
    for pr in prs:
        for lane in pr["lane"].split(","):
            if lane != "none":
                in_flight.setdefault(lane, []).append(pr)
    queued: dict[str, list[dict]] = {}
    for i in issues:
        if "ready" in i["names"] and "held" not in i["names"] and i["number"] not in taken:
            for lane in lane_of(i["names"]).split(","):
                queued.setdefault(lane, []).append(i)
    # The Plan names today's lanes; labels outlive the lane sets that made them.
    base = plan_lanes(b.get("body", "")) or lane_labels()
    names = set(base) | set(lanes) | set(in_flight) | (set(queued) - {"none"})
    for lane in sorted(names):
        seat = lanes.get(lane)
        here = in_flight.get(lane, [])
        prs_here = ",".join(str(p["number"]) for p in here) or "none"
        q = len(queued.get(lane, []))
        if not here and q == 0:
            status = "IDLE"
        elif not seat:
            status = "UNSEATED"
        elif not here:
            status = "WAITING"
        else:
            status = "BUSY"
        out.append(
            f"LANE|{lane}|coordinator={seat['agent'] if seat else 'none'}"
            f"|thread={seat['thread'] if seat else 'none'}|in_flight={prs_here}|queued={q}|{status}"
        )
        # A seated lane at work with its queue running out: schedule before it idles.
        if seat and status != "IDLE" and q < int(os.environ.get("AOS_QUEUE_LOW", "2")):
            out.append(f"QUEUE-LOW|{lane}|queued={q}")

    for i in queued.get("none", []):
        out.append(f"UNLANED|{i['number']}|{priority(i['names'])}|{i['title']}")
    for i in sorted(issues, key=lambda r: r["number"]):
        if priority(i["names"]) == "none" and not (i["names"] & NOT_NEW):
            out.append(f"NEW|{i['number']}|{i['title']}")
    # A draft with no lane is someone's work in progress, a designer's spec
    # PR included; only a PR asking for review can be abandoned.
    orphans = {}
    for pr in prs:
        if pr["lane"] == "none" and not pr["isDraft"]:
            orphans[str(pr["number"])] = clocks.get("orphans", {}).get(str(pr["number"]), iso(now()))
    flags_now, every, sweep_ok = run_pr_sweep(clocks, problems, sweep_state)
    fresh = {"orphans": orphans}
    if sweep_ok or "flags" not in load_state("clocks"):
        # After a failed read, keep the file's flags; write ours only when the
        # file has none yet (the first, migrating run).
        fresh["flags"] = flags_now
    clocks = merge_clocks(fresh)
    clocks.setdefault("flags", {})
    for pr in prs:
        key_n = str(pr["number"])
        if key_n in clocks["orphans"]:
            out.append(f"ORPHAN|{pr['number']}|age_m={minutes_since(clocks['orphans'][key_n])}|{pr['title']}")

    turn = read_turn()
    out.append(turn_line(turn))
    red = read_main_red()
    if red:
        out.append(main_red_line(red))
    turn_busy = bool(turn) and not turn_free(turn)
    if turn_busy:
        # #47: a lane holds the turn with no land running. Idle from the newer
        # of its last land beat and its last take or renewal.
        rec = read_land(turn["lane"])
        if land_state(rec) != "live":
            idle = min(minutes_since(turn["at"]), minutes_since(rec["at"]) if rec else 10**6)
            if idle >= int(os.environ.get("AOS_LAND_IDLE_M", "20")):
                out.append(
                    f"STALL|merge-turn|LAND-{land_state(rec).upper()}|lane={turn['lane']}"
                    f"|pr={(rec or {}).get('pr') or 'none'}|step={(rec or {}).get('step') or 'none'}|idle_m={idle}"
                )
    lane_by_pr = {str(p["number"]): p["lane"] for p in prs}
    tops, under = stacks(prs)
    review_m = int(os.environ.get("AOS_STALL_REVIEW_M", "30"))
    flag_m = int(os.environ.get("AOS_STALL_FLAG_M", "45"))
    for pr_n, (flag, first) in sorted(clocks["flags"].items(), key=lambda kv: int(kv[0])):
        if not sweep_ok:
            break
        if pr_n in off_board:
            continue
        age = minutes_since(first)
        lane = lane_by_pr.get(pr_n, "none")
        # pr-sweep.sh prints NOSTART only once the draft is old enough: a stall at once.
        limit = review_m if flag == "REVIEW" else 0 if flag == "NOSTART" else flag_m
        kind = "STALL" if age >= limit else "FLAG"
        if flag == "READY" and turn_busy and int(pr_n) not in turn.get("prs", []):
            kind = "FLAG"
        extra = ""
        if flag == "REVIEW" and pr_n in tops:
            # A lower PR of a stack waits for the one review owner at its top.
            kind = "FLAG"
            extra = f"|stack_top={tops[pr_n]}"
        elif flag == "REVIEW":
            # A sibling under review (unsigned, past REVIEW) means this PR is
            # queued behind the lane's one review owner, not abandoned.
            busy = any(
                lane != "none"
                and p["lane"] == lane
                and str(p["number"]) != pr_n
                and every.get(str(p["number"]), ("WIP", "-"))[0]
                not in ("REVIEW", "WIP", "NOSTART", "READY", "HELD", "RED")
                and every.get(str(p["number"]), ("WIP", "-"))[1] == "-"
                for p in prs
            )
            extra = f"|lane_busy={'yes' if busy else 'no'}"
        out.append(f"{kind}|{pr_n}|{flag}|lane={lane}|flag_age_m={age}{extra}")

    busy_prs = [p for p in prs if p["lane"] != "none" and not p["isDraft"]]
    if len({p["lane"] for p in busy_prs}) >= 2:
        try:
            matrix = collision_matrix(busy_prs, st)
            lane_of_pr = {str(p["number"]): p["lane"] for p in busy_prs}
            files = {
                parts[1]: parts[2]
                for parts in (ln.split("|") for ln in matrix.splitlines())
                if parts[0] == "FILES" and len(parts) > 2
            }
            seen = set(st.get("collisions", [])) if collisions_seen else set()
            for line in matrix.splitlines():
                parts = line.split("|")
                if parts[0] != "COLLIDE" or len(parts) < 3:
                    continue
                a, b2 = parts[1], parts[2]
                pair = "-".join(sorted((a, b2)))
                if lane_of_pr.get(a) == lane_of_pr.get(b2) or pair in seen:
                    continue
                if a in under.get(b2, set()) or b2 in under.get(a, set()):
                    continue  # one chain: the upper PR carries the lower one's files
                seen.add(pair)
                out.append(
                    f"{line}|lanes={lane_of_pr.get(a)},{lane_of_pr.get(b2)}"
                    f"|files={files.get(a, '?')},{files.get(b2, '?')}"
                )
            if collisions_seen:
                st["collisions"] = sorted(seen)
        except Instrument as exc:
            problems.append(f"collision-matrix|{exc}")

    out.append(f"MARK|{mark(all_acts, st['last_id'])}")
    return out, problems, b


def stacks(prs: list[dict]) -> tuple[dict[str, int], dict[str, set[str]]]:
    """A stack is PRs each based on the branch of the PR below it. Returns, for
    each PR that has a PR stacked on it, the stack's top PR (the highest number
    where the stack forks), and for every PR the PRs below it on its chain down
    to the stack's bottom. Two siblings on one lower PR are not below each other."""
    by_head = {p.get("headRefName"): p for p in prs if p.get("headRefName")}
    above: dict[int, list[dict]] = {}
    for p in prs:
        below = by_head.get(p.get("baseRefName"))
        if below is not None and below is not p:
            above.setdefault(below["number"], []).append(p)
    tops: dict[str, int] = {}
    under: dict[str, set[str]] = {}
    for p in prs:
        cur, seen = p, {p["number"]}
        while above.get(cur["number"]):
            cur = max(above[cur["number"]], key=lambda q: q["number"])
            if cur["number"] in seen:
                break
            seen.add(cur["number"])
        if cur is not p:
            tops[str(p["number"])] = cur["number"]
        cur, seen = p, {p["number"]}
        while (below := by_head.get(cur.get("baseRefName"))) is not None and below["number"] not in seen:
            cur = below
            seen.add(cur["number"])
        under[str(p["number"])] = {str(n) for n in seen - {p["number"]}}
    return tops, under


def collision_matrix(busy_prs: list[dict], st: dict) -> str:
    """collision-matrix.sh makes a REST call per PR. Run it again only when the
    set of PRs or one of their heads moved; the caller's state keeps the last
    answer."""
    heads = sorted(f"{p['number']}@{p.get('headRefOid') or '?'}" for p in busy_prs)
    cached = st.get("collision_cache") or {}
    if cached.get("heads") == heads and "?" not in "".join(heads):
        return cached.get("out", "")
    matrix = run(["bash", COLLISION, *[str(p["number"]) for p in busy_prs]])
    # A PR whose files read failed has no FILES line: never keep that answer.
    have = {ln.split("|")[1] for ln in matrix.splitlines() if ln.startswith("FILES|")}
    if all(str(p["number"]) in have for p in busy_prs):
        st["collision_cache"] = {"heads": heads, "out": matrix}
    else:
        st.pop("collision_cache", None)
    return matrix


def stamp_director() -> None:
    """The director touched the board: the watch may beat for it a while."""
    write_atomic(home() / "board" / "director-alive", iso(now()) + "\n")


def cmd_sweep(_args) -> int:
    st = load_state("director")
    lines, problems, b = collect("director", st, str(home() / "board" / "pr-sweep.state"))
    for line in lines:
        if line.startswith("MARK|"):
            for p in problems:
                print(f"INSTRUMENT|{p}")
        print(line)
    if b is None:
        return 0
    stamp_director()
    save_state("director", st)
    return 2 if problems else 0


def cmd_candidates(_args, hints: bool = True) -> int:
    issues = open_issues()
    taken = taken_by(open_prs())
    batch: dict[str, list[int]] = {}
    for i in by_priority([i for i in issues if priority(i["names"]) != "none"]):
        # A batch hint: candidates and untaken ready work that share an area label.
        if i["number"] not in taken and not (i["names"] & (NOT_CANDIDATE - {"ready"})):
            for area in area_of(i["names"]).split(","):
                if area != "none":
                    batch.setdefault(area, []).append(i["number"])
        kind = next((k for k in KINDS if k in i["names"]), "none")
        areas = ",".join(sorted(i["names"] - NOT_CANDIDATE - NOT_AREA - set(PRIORITIES) - set(KINDS))) or "none"
        pr = taken.get(i["number"])
        if DESIGN in i["names"]:
            print(
                f"DESIGN|{i['number']}|{priority(i['names'])}|{kind}|{areas}"
                f"|taken_by={pr if pr else 'none'}|{i['title']}"
            )
        elif not (i["names"] & NOT_CANDIDATE) and pr is None:
            print(f"CANDIDATE|{i['number']}|{priority(i['names'])}|{kind}|{areas}|{i['title']}")
    if not hints:
        return 0
    for area, ns in sorted(batch.items()):
        if len(ns) >= 2:
            print(f"BATCH|{area}|{','.join(str(n) for n in sorted(ns))}")
    print(f"OPEN|{sum(1 for i in issues if LABEL not in i['names'])}")
    return 0


def cmd_offboard(args) -> int:
    gh(
        "label",
        "create",
        OFF_BOARD,
        "--color",
        "bfbfbf",
        "--description",
        "Owner: kept off the active board; the sweep skips it",
        "--force",
    )
    for n in args.numbers:
        gh("issue", "edit", str(n), "--add-label", OFF_BOARD)
        print(f"OFFBOARD|{n}")
    return 0


def cmd_inbox(args) -> int:
    lane = args.lane
    b = find_board()
    if not b:
        print("BOARD|none")
        return 0
    n = b["number"]
    board_acts = acts(comments(n))
    all_acts = previous_acts(b) + board_acts
    print(board_line(b, board_acts))
    key = lane_key(lane)
    st = load_state(key)
    if "last_id" not in st:
        # A new seat starts at now: a replacement must not replay the stand-
        # downs and orders the board gave the seat it replaces.
        st = {"last_id": mark(all_acts, 0)}
        save_state(key, st)
    seat = roster(all_acts).get(lane)
    me = os.environ.get("AOS_AGENT", "")
    if seat and seat["agent"] == me and not seat["here"]:
        print(f"ROTATED|{previous_board(b)}|{n}")
    print(f"SEAT|{lane}|{seat['agent'] if seat else 'none'}")
    for a in all_acts:
        if a["id"] > st["last_id"] and a["action"] == "directive" and a["fields"].get("lane") in (lane, "all"):
            print_act("DIRECTIVE", a)
    taken = taken_by(open_prs())
    queue = by_priority(
        [
            i
            for i in open_issues()
            if "ready" in i["names"]
            and f"lane:{lane}" in i["names"]
            and "held" not in i["names"]
            and i["number"] not in taken
        ]
    )
    for i in queue:
        print(f"QUEUE|{i['number']}|{priority(i['names'])}|{i['title']}")
    if not queue:
        print("QUEUE|empty")
    print(f"MARK|{mark(all_acts, st['last_id'])}")
    return 0


def cmd_ack(args) -> int:
    key = lane_key(args.lane) if args.lane else "director"
    st = load_state(key)
    st["last_id"] = max(st.get("last_id", 0), args.id)
    save_state(key, st)
    if key == "director":
        stamp_director()
    print(f"ACK|{st['last_id']}")
    return 0


def body_template(day: str, previous: int | None, plan: str) -> str:
    return (
        f"<!-- board heartbeat={iso(now())} -->\n"
        f"# Active board {day}\n\n"
        f"Previous board: {('#' + str(previous)) if previous else 'none'}\n\n"
        f'The protocol is pr-protocol/references/active-board.md. The report for this board '
        f"is its last comment, posted when the board rotates.\n\n"
        f"{PLAN_HEAD}\n\n{plan.strip()}\n"
    )


def with_heartbeat(body: str) -> str:
    lines = (body or "").splitlines()
    beat = f"<!-- board heartbeat={iso(now())} -->"
    if lines and HEARTBEAT.match(lines[0]):
        lines[0] = beat
    else:
        lines.insert(0, beat)
    return "\n".join(lines) + "\n"


def with_file(text: str, *args: str) -> str:
    with tempfile.NamedTemporaryFile("w", suffix=".md", delete=False) as f:
        f.write(text)
    try:
        return gh(*args, "--body-file", f.name)
    finally:
        os.unlink(f.name)


def build_report(b: dict, board_acts: list[dict]) -> str:
    since = b["createdAt"]
    skip = f'-label:"{LABEL}"'  # in the search, so a list and its search count agree
    merged = gh_json(
        "pr",
        "list",
        "--state",
        "merged",
        "--search",
        f"merged:>={since}",
        "--limit",
        "200",
        "--json",
        "number,title,labels",
    )
    closed = gh_json(
        "issue",
        "list",
        "--state",
        "closed",
        "--search",
        f"closed:>={since} {skip}",
        "--limit",
        "300",
        "--json",
        "number,title,stateReason,labels",
    )
    opened = gh_json(
        "issue",
        "list",
        "--state",
        "all",
        "--search",
        f"created:>={since} {skip}",
        "--limit",
        "300",
        "--json",
        "number,title,labels",
    )

    # A full list may be cut short: search counts the rest, and the report says
    # how many it lists. A search error raises, so a rotation fails closed. A
    # search that timed out (incomplete_results) counts low: the report says
    # "at least", and the rotation goes on.
    def total(rows: list, limit: int, query: str) -> str | None:
        """The count to print when the list may be cut short, else None."""
        if len(rows) < limit:
            return None
        out = gh(
            "api",
            "-X",
            "GET",
            "search/issues",
            "-f",
            f"q=repo:{repo()} {query}",
            "-f",
            "per_page=1",
            "--jq",
            '"\\(.total_count) \\(.incomplete_results)"',
        ).split()
        if len(out) != 2 or not out[0].isdigit() or out[1] not in ("true", "false"):
            raise Instrument(f"search count returned {' '.join(out)[:80]!r}")
        n = max(int(out[0]), len(rows))
        if out[1] == "true":
            return f"at least {n}"
        return str(n) if n > len(rows) else None

    totals = {
        "merged": total(merged, 200, f"is:pr is:merged merged:>={since}"),
        "closed": total(closed, 300, f"is:issue is:closed closed:>={since} {skip}"),
        "opened": total(opened, 300, f"is:issue created:>={since} {skip}"),
    }
    prs = open_prs()
    issues = open_issues()
    taken = taken_by(prs)
    out = [f"## Report: board #{b['number']}, {since} to {iso(now())}", ""]

    def names(row):
        return {x["name"] for x in row.get("labels", [])}

    def lane(row):
        lab = lane_of(names(row))
        return "" if lab == "none" else f" [lane:{lab}]"

    def head(title, rows, n):
        if n is None:
            return f"### {title} ({len(rows)})"
        cut = "may be truncated" if n.startswith("at least") else "truncated"
        return f"### {title} ({n}; {len(rows)} listed, the rest {cut})"

    out.append(head("Merged", merged, totals["merged"]))
    out += [f"- #{p['number']} {p['title']}{lane(p)}" for p in sorted(merged, key=lambda r: r["number"])]
    closed = [i for i in closed if LABEL not in names(i)]
    out += ["", head("Issues closed", closed, totals["closed"])]
    out += [
        f"- #{i['number']} {i['title']} ({(i.get('stateReason') or 'closed').lower()})"
        for i in sorted(closed, key=lambda r: r["number"])
    ]
    opened = [i for i in opened if LABEL not in names(i)]
    out += ["", head("Issues opened", opened, totals["opened"])]
    out += [f"- #{i['number']} {i['title']}" for i in sorted(opened, key=lambda r: r["number"])]
    laned = [p for p in prs if p["lane"] != "none"]
    out += ["", f"### Open lane PRs ({len(laned)})"]
    out += [f"- #{p['number']} {p['title']} [lane:{p['lane']}]{' (draft)' if p['isDraft'] else ''}" for p in laned]
    reports = [
        (a["fields"].get("lane", "director"), m.group(1).strip())
        for a in board_acts
        for m in [FOLLOWUPS.search("\n".join(a["lines"]))]
        if m and m.group(1).strip().lower() != "none"
    ]
    out += ["", f"### Follow-ups reported ({len(reports)})"]
    out += [f"- lane {lab}: {f}" for lab, f in reports]
    designs = [" ".join(a["lines"])[:200] for a in board_acts if a["action"] == "design-done"]
    out += ["", f"### Designs handed back ({len(designs)})"]
    out += [f"- {d}" for d in designs]
    q = [i for i in issues if "ready" in i["names"] and i["number"] not in taken]
    out += ["", f"### Ready, not started ({len(q)})"]
    out += [f"- #{i['number']} {i['title']} [lane:{lane_of(i['names'])}]" for i in q]
    return "\n".join(out) + "\n"


def cmd_report(_args) -> int:
    b = find_board()
    if not b:
        print("BOARD|none")
        return 0
    sys.stdout.write(build_report(b, acts(comments(b["number"]))))
    return 0


def cmd_open(args) -> int:
    with locked():
        old = find_board()
        if old and local_date(parse_iso(old["createdAt"])) == local_date(now()) and not args.force:
            print(f"REFUSED|board #{old['number']} was opened today; pass --force to rotate anyway")
            return 1
        # The report first: a read that fails here leaves the old board open
        # and nothing created, so the next tick retries the whole rotation.
        report = build_report(old, acts(comments(old["number"]))) if old else ""
        day = local_date(now())
        body = body_template(
            day,
            old["number"] if old else None,
            plan_of(old["body"]) if old else "(the director writes the plan here)",
        )
        url = with_file(body, "issue", "create", "--title", f"Active board {day}", "--label", LABEL).strip()
        m = re.search(r"/issues/(\d+)\s*$", url)
        if not m:
            raise Instrument(f"issue create returned no issue URL: {url[:200]}")
        new = int(m.group(1))
        write_atomic(pointer(), f"{new}\n")
        if old:
            with_file(report + f"\nNext board: #{new}\n", "issue", "comment", str(old["number"]))
            gh("issue", "close", str(old["number"]), "--reason", "completed")
    print(f"BOARD|{new}|opened={day}|previous={old['number'] if old else 'none'}")
    return 0


def cmd_plan(args) -> int:
    plan = Path(args.file).read_text()
    with locked():
        b = find_board()
        if not b:
            print("BOARD|none")
            return 1
        head, sep, _ = b["body"].partition(PLAN_HEAD + "\n")
        body = (head if sep else b["body"].rstrip() + "\n\n") + f"{PLAN_HEAD}\n\n{plan.strip()}\n"
        with_file(with_heartbeat(body), "issue", "edit", str(b["number"]))
    print(f"PLAN|{b['number']}|updated")
    return 0


def beat() -> dict | None:
    with locked():
        b = find_board()
        if b:
            with_file(with_heartbeat(b["body"]), "issue", "edit", str(b["number"]))
    return b


def cmd_heartbeat(_args) -> int:
    b = beat()
    if not b:
        print("BOARD|none")
        return 1
    stamp_director()
    print(f"HEARTBEAT|{b['number']}|{iso(now())}")
    return 0


TITLE_MAX = 60
ROLES = {"director": "PR Director", "coordinator": "PR Coordinator", "designer": "PR Designer", "adopter": "PR Adopter"}


def cmd_title(args) -> int:
    """One title per launched seat, so every launch names its role and subject
    the same way. `mode=generate` (AOS_THREAD_TITLES) means the launcher also
    asks T3 to regenerate the title once the seat has answered."""
    if THREAD_TITLES not in ("template", "generate"):
        raise Instrument(f"AOS_THREAD_TITLES is {THREAD_TITLES!r}: use template or generate")
    role = ROLES[args.role]
    need = {"coordinator": "lane", "designer": "issue", "adopter": "pr"}.get(args.role)
    if need and getattr(args, need) is None:
        print(f"TITLE-REFUSED|{args.role} needs --{need}")
        return 1
    if args.role == "director":
        title = role
    elif args.role == "coordinator":
        lane = "-".join(w.capitalize() for w in args.lane.split("-"))
        title = f"{role}: Lane: {lane}"
    else:
        n = args.issue if args.role == "designer" else args.pr
        kind = "issue" if args.role == "designer" else "pr"
        # `;` separates the director's `launched:` entries, so a title never holds one.
        subject = " ".join(gh_json(kind, "view", str(n), "--json", "title")["title"].split()).replace(";", ",")
        title = f"{role}: #{n} {subject}"
    if len(title) > TITLE_MAX:
        title = title[: TITLE_MAX - 1].rstrip() + "…"
    print(f"TITLE|mode={THREAD_TITLES}|{title}")  # the free text last: a `|` in it stays in the title
    return 0


def cmd_watch(args) -> int:
    from board_watch import watch

    return watch(args, collect, beat)


def cmd_labels(args) -> int:
    wanted = [
        (LABEL, "0e8a16", "The open one is the director's board; closed ones are reports"),
        ("ready", "1d76db", "Director: scheduled; a lane may start it"),
        ("held", "b60205", "Director: do not start or merge until the board says so"),
        (OFF_BOARD, "bfbfbf", "Owner: kept off the active board; the sweep skips it"),
    ]
    for lane in [x for x in args.lanes.split(",") if x]:
        if not re.fullmatch(r"[a-z0-9-]+", lane) or lane == "all":
            print(f"REFUSED|lane name must be lowercase letters, digits, hyphens, not 'all': {lane}")
            return 1
        wanted.append((f"lane:{lane}", "c5def5", f"Board lane {lane}"))
    for name, color, desc in wanted:
        gh("label", "create", name, "--color", color, "--description", desc, "--force")
        print(f"LABEL|{name}")
    return 0


def cmd_merge_turn(args) -> int:
    from board_turn import merge_turn

    return merge_turn(args)


def cmd_main_red(args) -> int:
    from board_turn import main_red

    return main_red(args)


def cmd_close(args) -> int:
    """Report and close one board: the stop rule's end of day, or a stray
    board a half-done rotation left open."""
    with locked():
        b = find_board()
        n = args.number or (b["number"] if b else None)
        if not n:
            print("BOARD|none")
            return 1
        target = issue(n)
        if target.get("state") != "OPEN":
            print(f"REFUSED|#{n} is not open")
            return 1
        report = build_report(target, acts(comments(n)))
        with_file(report, "issue", "comment", str(n))
        gh("issue", "close", str(n), "--reason", "completed")
        if pointer().exists() and pointer().read_text().strip() == str(n):
            pointer().unlink()
    print(f"CLOSED|{n}")
    return 0


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(prog="board.py", description=__doc__.split("\n\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    s = sub.add_parser("show")
    s.add_argument("--plan", action="store_true", help="also print the Plan text")
    sub.add_parser("sweep")
    sub.add_parser("candidates")
    p = sub.add_parser("offboard")
    p.add_argument("numbers", nargs="+", type=int)
    s = sub.add_parser("inbox")
    s.add_argument("--lane", required=True)
    s = sub.add_parser("ack")
    s.add_argument("id", type=int)
    s.add_argument("--lane")
    s = sub.add_parser("open")
    s.add_argument("--force", action="store_true")
    s = sub.add_parser("plan")
    s.add_argument("--file", required=True)
    sub.add_parser("heartbeat")
    sub.add_parser("report")
    s = sub.add_parser("labels")
    s.add_argument("--lanes", default="")
    s = sub.add_parser("title", help="the title of a seat's thread")
    s.add_argument("role", choices=sorted(ROLES))
    s.add_argument("--lane")
    s.add_argument("--issue", type=int)
    s.add_argument("--pr", type=int)
    s = sub.add_parser("close")
    s.add_argument("number", type=int, nargs="?")
    from board_turn import add_parser as add_turn_parser
    from board_watch import add_parser as add_watch_parser

    add_turn_parser(sub)
    add_watch_parser(sub)
    args = ap.parse_args(argv)
    fn = {
        "show": cmd_show,
        "sweep": cmd_sweep,
        "candidates": cmd_candidates,
        "offboard": cmd_offboard,
        "inbox": cmd_inbox,
        "ack": cmd_ack,
        "open": cmd_open,
        "plan": cmd_plan,
        "heartbeat": cmd_heartbeat,
        "report": cmd_report,
        "labels": cmd_labels,
        "merge-turn": cmd_merge_turn,
        "main-red": cmd_main_red,
        "close": cmd_close,
        "title": cmd_title,
        "watch": cmd_watch,
    }[args.cmd]
    try:
        return fn(args)
    except Instrument as exc:
        print(f"INSTRUMENT|{exc}")
        return 2
    except Exception as exc:
        if args.cmd not in ("merge-turn", "main-red"):
            raise
        # A crash must not exit 1: a seat reads 1 as busy and waits on a turn it never asked for.
        print(f"INSTRUMENT|{args.cmd} {args.op}: {type(exc).__name__}: {exc}")
        return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
