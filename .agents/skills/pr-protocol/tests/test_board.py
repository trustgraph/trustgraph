"""`board.py`: the active board's reads, rotation, and the two tick tables."""
from __future__ import annotations

import json
import os
import re
import stat
import subprocess
import sys
from pathlib import Path

import pytest

SKILL = Path(__file__).resolve().parents[1]
SCRIPT = SKILL / "scripts" / "board.py"
NOW = "2026-11-13T22:00:00Z"

FAKE_GH = f"#!{sys.executable}\n" + r'''import json, os, re, sys
args = sys.argv[1:]
world = json.load(open(os.environ["FAKE_WORLD"]))
def log(entry):
    with open(os.environ["FAKE_LOG"], "a") as f:
        f.write(json.dumps(entry) + "\n")
def out(obj):
    sys.stdout.write(json.dumps(obj)); sys.exit(0)
def read(entry):
    with open(os.environ["FAKE_LOG"] + ".reads", "a") as f:
        f.write(json.dumps(entry) + "\n")
def flag(name):
    return args[args.index(name) + 1] if name in args else None
if args[:2] == ["repo", "view"]:
    print("acme/w"); sys.exit(0)
def rest_pages(rows):
    return [rows[i:i + 100] for i in range(0, len(rows), 100)] or [[]]
def rest_issue(r):
    return {"number": r["number"], "title": r["title"], "labels": r["labels"], "created_at": r["createdAt"],
            "assignees": r.get("assignees", [])}
def rest_pr(r):
    return {"number": r["number"], "title": r["title"], "draft": r.get("isDraft", False), "labels": r["labels"],
            "body": r.get("body"), "created_at": r["createdAt"],
            "head": {"sha": r.get("headRefOid", "0" * 40), "ref": r.get("headRefName", "pr/x")},
            "base": {"ref": r.get("baseRefName", "main")}}
def gql_prs(rows, gone=None):
    # Cursor paging: the cursor is the last row's number, so a row that closes moves no other row.
    opts = {args[i + 1].split("=", 1)[0]: args[i + 1].split("=", 1)[1] for i, a in enumerate(args) if a == "-f"}
    page = rows
    if opts.get("after"):
        order = [r["number"] for r in rows]
        page = [r for r in rows if r["number"] != gone and order.index(r["number"]) > order.index(int(opts["after"]))]
    nodes = page[:100]
    out({"data": {"repository": {"pullRequests": {
        "pageInfo": {"hasNextPage": len(page) > 100, "endCursor": str(nodes[-1]["number"]) if nodes else None},
        "nodes": [{"number": r["number"], "title": r["title"], "isDraft": r.get("isDraft", False),
                   "createdAt": r["createdAt"], "body": r.get("body") or "",
                   "headRefOid": r.get("headRefOid", "0" * 40), "headRefName": r.get("headRefName", "pr/x"),
                   "baseRefName": r.get("baseRefName", "main"),
                   "labels": {"nodes": [{"name": lab["name"]} for lab in r["labels"]]}} for r in nodes]}}}})
if args[:2] == ["api", "graphql"] and "pullRequests(states: OPEN" in " ".join(args):
    if os.environ.get("FAKE_FAIL_OPEN"):
        sys.stderr.write("HTTP 502"); sys.exit(1)
    if os.environ.get("FAKE_PR_NO_CURSOR"):
        out({"data": {"repository": {"pullRequests": {"pageInfo": {"hasNextPage": True, "endCursor": None},
                                                       "nodes": []}}}})
    gql_prs(world["open_prs"], world.get("closes_between_pages"))
if args[:3] == ["api", "--paginate", "--slurp"]:
    if os.environ.get("FAKE_FAIL_OPEN"):
        sys.stderr.write("HTTP 502"); sys.exit(1)
    path = args[3]
    if "/issues?" in path:
        # The real endpoint lists pull requests too.
        rows = [rest_issue(r) for r in world["open_issues"]] + [dict(rest_pr(r), pull_request={}) for r in world["open_prs"][:1]]
        out(rest_pages(rows))
if args[:2] == ["issue", "view"]:
    out(world["issues"][args[2]])
if args[:2] == ["label", "list"]:
    if not world.get("labels"):
        sys.exit(0)  # gh prints nothing, not [], when no label matches
    out([{"name": n} for n in world.get("labels", [])])
if args[:2] == ["issue", "list"]:
    if flag("--search"):
        read({"list": flag("--state"), "search": flag("--search")})
    if os.environ.get("FAKE_FAIL_SEARCH") and flag("--search"):
        sys.stderr.write("search down"); sys.exit(1)
    if flag("--state") == "all":
        out(world.get("opened", []))
    if flag("--label") == "active-board":
        out([{"number": int(n), "createdAt": i["createdAt"]} for n, i in world["issues"].items()
             if i["state"] == "OPEN" and any(l["name"] == "active-board" for l in i["labels"])])
    if flag("--state") == "closed":
        out(world.get("closed", []))
if args[:2] == ["pr", "view"]:
    st = world.get("pr_state", {}).get(args[2], "OPEN")
    closed = None if st == "OPEN" else world.get("pr_closed", {}).get(args[2], "2026-11-13T21:00:00Z")
    out({"state": st, "closedAt": closed, "title": world.get("pr_titles", {}).get(args[2], "")})
if args[:2] == ["pr", "list"]:
    out(world.get("merged", []))
if args[:4] == ["api", "-X", "GET", "search/issues"]:
    q = flag("-f")[len("q="):]
    read({"count": q})
    if os.environ.get("FAKE_FAIL_COUNT"):
        sys.stderr.write("search down"); sys.exit(1)
    kind = "merged" if "is:merged" in q else "closed" if "is:closed" in q else "opened"
    n = world.get("totals", {}).get(kind, len(world.get(kind, [])))
    print(n if isinstance(n, str) else "%d %s" % (n, "true" if world.get("incomplete") else "false"))
    sys.exit(0)
if args[0] == "api":
    n = re.search(r"issues/(\d+)/comments", args[1]).group(1)
    for c in world.get("comments", {}).get(n, []):
        print(json.dumps(c))
    sys.exit(0)
if args[:2] == ["issue", "create"]:
    log({"create": open(flag("--body-file")).read(), "title": flag("--title")})
    print("https://github.com/acme/w/issues/%d" % world.get("next", 900)); sys.exit(0)
if args[:2] == ["issue", "edit"] and flag("--add-label"):
    log({"add-label": flag("--add-label"), "to": args[2]}); sys.exit(0)
if args[:2] in (["issue", "edit"], ["issue", "comment"]):
    log({args[1]: args[2], "body": open(flag("--body-file")).read()}); sys.exit(0)
if args[:2] == ["issue", "close"]:
    log({"close": args[2]}); sys.exit(0)
if args[:2] == ["label", "create"]:
    log({"label": args[2]}); sys.exit(0)
sys.stderr.write("fake gh: unhandled " + " ".join(args) + "\n"); sys.exit(1)
'''


def tag(action, agent="dir-1", lane=None):
    """Assembled, never pasted: a whole live tag in a source file is a live act."""
    extra = f" lane={lane}" if lane else ""
    return "<!-" + f"- @aos action={action} skill=s agent={agent}[r|m:e]@box{extra} -->"


def act(cid, action, text="", agent="dir-1", lane=None, at="2026-11-13T21:00:00Z"):
    sig = f"{agent}[r|m:e]@box"
    return {"id": cid, "created_at": at, "body": f"{tag(action, agent, lane)}\n{text}\n\n{sig}"}


def label(*names):
    return [{"name": n} for n in names]


def board_issue(n=500, created="2026-11-13T08:00:00Z", beat="2026-11-13T21:50:00Z",
                state="OPEN", plan="lane a: bugs"):
    body = f"<!-- board heartbeat={beat} -->\n# Active board\n\n## Plan\n\n{plan}\n"
    return {"number": n, "state": state, "createdAt": created, "title": "Active board",
            "body": body, "labels": label("active-board")}


class World:
    def __init__(self, tmp_path: Path):
        self.tmp = tmp_path
        self.data = {"issues": {"500": board_issue()}, "open_issues": [], "open_prs": [],
                     "comments": {"500": []}}
        self.home = tmp_path / "aos"
        self.log = tmp_path / "log.jsonl"
        self.sweep_out = ""
        bin_dir = tmp_path / "bin"
        bin_dir.mkdir()
        gh = bin_dir / "gh"
        gh.write_text(FAKE_GH)
        gh.chmod(gh.stat().st_mode | stat.S_IEXEC)
        self.bin = bin_dir

    def stub(self, name: str, text: str) -> Path:
        p = self.tmp / name
        p.write_text(f"#!/usr/bin/env bash\ncat <<'EOF'\n{text}\nEOF\n")
        return p

    def run(self, *args, now=NOW, env=None):
        (self.tmp / "world.json").write_text(json.dumps(self.data))
        extra, env = env, os.environ.copy()
        env.update(PATH=f"{self.bin}:{env['PATH']}", FAKE_WORLD=str(self.tmp / "world.json"),
                   FAKE_LOG=str(self.log), AOS_BOARD_HOME=str(self.home), AOS_BOARD_NOW=now,
                   GH_REPO="acme/w", TZ="UTC",
                   AOS_PR_SWEEP_SH=str(self.stub("sweep.sh", self.sweep_out)),
                   AOS_COLLISION_SH=str(self.tmp / "collide.sh"))
        if not (self.tmp / "collide.sh").exists():
            self.stub("collide.sh", "")
        env.update(extra or {})
        proc = subprocess.run([sys.executable, str(SCRIPT), *args], env=env, capture_output=True,
                              text=True, cwd=self.tmp)
        return proc

    def reads(self):
        p = Path(str(self.log) + ".reads")
        return [json.loads(l) for l in p.read_text().splitlines()] if p.exists() else []

    def writes(self):
        if not self.log.exists():
            return []
        return [json.loads(l) for l in self.log.read_text().splitlines()]


@pytest.fixture
def world(tmp_path):
    return World(tmp_path)


def lines(proc, kind):
    return [l for l in proc.stdout.splitlines() if l.startswith(kind + "|")]


def test_show_finds_the_board_by_label_and_writes_the_pointer(world):
    world.data["comments"]["500"] = [act(1, "director-claim", "t3: thread=T-dir")]
    proc = world.run("show")
    assert proc.returncode == 0, proc.stdout + proc.stderr
    assert proc.stdout.strip() == ("BOARD|500|opened=2026-11-13|rotate=no|director=dir-1[r|m:e]@box"
                                   "|thread=T-dir|heartbeat_m=10|live=yes")
    assert (world.home / "active-board").read_text() == "500\n"


def test_a_pointer_to_a_closed_board_falls_back_to_the_label(world):
    world.home.mkdir()
    (world.home / "active-board").write_text("400\n")
    world.data["issues"]["400"] = board_issue(400, state="CLOSED")
    proc = world.run("show")
    assert lines(proc, "BOARD")[0].startswith("BOARD|500|")
    assert (world.home / "active-board").read_text() == "500\n"


def test_no_board(world):
    world.data["issues"] = {}
    assert world.run("show").stdout.strip() == "BOARD|none"


def test_stale_heartbeat_reads_as_no_live_director(world):
    world.data["comments"]["500"] = [act(1, "director-claim")]
    proc = world.run("show", now="2026-11-13T23:00:00Z")
    assert "|heartbeat_m=70|live=no" in proc.stdout


def test_newest_claim_wins_and_its_stand_down_clears_it(world):
    world.data["comments"]["500"] = [act(1, "director-claim", agent="dir-1"),
                                     act(2, "director-claim", agent="dir-2")]
    assert "|director=dir-2[r|m:e]@box|" in world.run("show").stdout
    world.data["comments"]["500"].append(act(3, "stand-down", agent="dir-2"))
    assert "|director=none|" in world.run("show").stdout


def test_rotation_is_due_on_a_new_day(world):
    world.data["issues"]["500"]["createdAt"] = "2026-11-12T08:00:00Z"
    assert "|rotate=due|" in world.run("show").stdout


def test_sweep_repeats_events_until_acked(world):
    world.data["comments"]["500"] = [act(1, "director-claim"),
                                     act(2, "register", "t3: thread=T-a", agent="co-a", lane="a"),
                                     act(3, "lane-report", "opened #12\nfollowups: #31", agent="co-a", lane="a")]
    first = world.run("sweep")
    assert first.returncode == 0, first.stdout + first.stderr
    assert [l.split("|")[2] for l in lines(first, "EVENT")] == ["register", "lane-report"]
    assert "  followups: #31" in first.stdout
    assert lines(first, "MARK") == ["MARK|3"]
    assert len(lines(world.run("sweep"), "EVENT")) == 2
    assert world.run("ack", "3").stdout.strip() == "ACK|3"
    assert lines(world.run("sweep"), "EVENT") == []


def test_sweep_lanes_new_orphans_and_taken_work(world):
    world.data["comments"]["500"] = [act(2, "register", "t3: thread=T-a", agent="co-a", lane="a"),
                                     act(3, "register", agent="co-b", lane="b")]
    world.data["open_issues"] = [
        {"number": 10, "title": "ready a, taken", "labels": label("P1", "bug", "ready", "lane:a"), "createdAt": NOW},
        {"number": 11, "title": "ready b", "labels": label("P2", "ready", "lane:b"), "createdAt": NOW},
        {"number": 12, "title": "ready, no lane", "labels": label("P2", "ready"), "createdAt": NOW},
        {"number": 13, "title": "fresh follow-up", "labels": label("bug"), "createdAt": NOW},
        {"number": 500, "title": "Active board", "labels": label("active-board"), "createdAt": NOW},
    ]
    world.data["open_prs"] = [
        {"number": 20, "title": "fix 10", "isDraft": True, "labels": label("lane:a"), "body": "Closes #10", "createdAt": NOW},
        {"number": 21, "title": "someone's PR", "isDraft": False, "labels": [], "body": "Refs #99", "createdAt": NOW},
    ]
    proc = world.run("sweep")
    assert lines(proc, "LANE") == [
        "LANE|a|coordinator=co-a[r|m:e]@box|thread=T-a|in_flight=20|queued=0|BUSY",
        "LANE|b|coordinator=co-b[r|m:e]@box|thread=none|in_flight=none|queued=1|WAITING",
    ]
    assert lines(proc, "UNLANED") == ["UNLANED|12|P2|ready, no lane"]
    assert lines(proc, "NEW") == ["NEW|13|fresh follow-up"]
    assert lines(proc, "ORPHAN") == ["ORPHAN|21|age_m=0|someone's PR"]


def test_a_lane_with_nothing_left_is_idle(world):
    world.data["comments"]["500"] = [act(2, "register", agent="co-a", lane="a")]
    assert lines(world.run("sweep"), "LANE") == [
        "LANE|a|coordinator=co-a[r|m:e]@box|thread=none|in_flight=none|queued=0|IDLE"]


def test_review_flag_turns_stall_after_thirty_minutes(world):
    world.data["open_prs"] = [{"number": 20, "title": "x", "isDraft": False, "labels": label("lane:a"),
                               "body": "", "createdAt": NOW}]
    world.sweep_out = "PR|20|REVIEW|head_age_m=5\nPR|21|QUIET|head_age_m=5"
    first = world.run("sweep", now="2026-11-13T22:00:00Z")
    assert lines(first, "FLAG") == ["FLAG|20|REVIEW|lane=a|flag_age_m=0|lane_busy=no"]
    later = world.run("sweep", now="2026-11-13T22:31:00Z")
    assert lines(later, "STALL") == ["STALL|20|REVIEW|lane=a|flag_age_m=31|lane_busy=no"]


def test_a_changed_flag_restarts_its_clock(world):
    world.sweep_out = "PR|20|REVIEW|x"
    world.run("sweep", now="2026-11-13T22:00:00Z")
    world.sweep_out = "PR|20|TIMEOUT|x"
    assert lines(world.run("sweep", now="2026-11-13T22:40:00Z"), "FLAG") == [
        "FLAG|20|TIMEOUT|lane=none|flag_age_m=0"]


def test_a_pr_sweep_error_is_an_instrument_exit(world):
    world.sweep_out = "WATCH-ERROR cannot-resolve-repo"
    proc = world.run("sweep")
    assert proc.returncode == 2
    assert "INSTRUMENT|pr-sweep|WATCH-ERROR cannot-resolve-repo" in proc.stdout


def numbered(n, start=0):
    return [{"number": i, "title": "t", "labels": [], "createdAt": NOW} for i in range(start, start + n)]


@pytest.mark.parametrize("count", [300, 301, 450])
def test_sweep_reads_every_open_issue_at_and_past_the_old_window(world, count):
    world.data["open_issues"] = numbered(count)
    proc = world.run("sweep")
    assert proc.returncode == 0, proc.stdout
    assert len(lines(proc, "NEW")) == count


@pytest.mark.parametrize("count", [100, 101, 230])
def test_candidates_see_a_claim_on_the_last_pr_at_and_past_the_old_window(world, count):
    world.data["open_issues"] = [{"number": 1, "title": "t", "labels": label("P2", "bug"), "createdAt": NOW}]
    prs = [{"number": i, "title": "t", "isDraft": True, "labels": [], "body": "", "createdAt": NOW}
           for i in range(1000, 1000 + count - 1)]
    prs.append({"number": 30, "title": "t", "isDraft": True, "labels": [], "body": "Closes #1", "createdAt": NOW})
    world.data["open_prs"] = prs
    proc = world.run("candidates")
    assert proc.returncode == 0, proc.stdout
    assert lines(proc, "CANDIDATE") == []


def test_a_pr_that_closes_between_pages_hides_no_later_claim(world):
    world.data["open_issues"] = [{"number": 1, "title": "t", "labels": label("P2", "bug"), "createdAt": NOW}]
    prs = [{"number": i, "title": "t", "isDraft": True, "labels": [], "body": "", "createdAt": NOW}
           for i in range(1000, 1100)]
    prs.append({"number": 30, "title": "t", "isDraft": True, "labels": [], "body": "Closes #1", "createdAt": NOW})
    prs += [{"number": i, "title": "t", "isDraft": True, "labels": [], "body": "", "createdAt": NOW}
            for i in range(2000, 2049)]
    world.data["open_prs"] = prs
    world.data["closes_between_pages"] = 1000
    proc = world.run("candidates")
    assert proc.returncode == 0, proc.stdout
    assert lines(proc, "CANDIDATE") == []


def test_a_pr_page_with_a_next_page_and_no_cursor_refuses(world):
    proc = world.run("candidates", env={"FAKE_PR_NO_CURSOR": "1"})
    assert proc.returncode == 2 and lines(proc, "INSTRUMENT"), proc.stdout


def test_a_pull_request_in_the_issues_endpoint_is_not_an_issue(world):
    world.data["open_issues"] = numbered(2)
    world.data["open_prs"] = [{"number": 77, "title": "p", "isDraft": True, "labels": [], "body": "",
                               "createdAt": NOW}]
    proc = world.run("sweep")
    assert sorted(lines(proc, "NEW")) == ["NEW|0|t", "NEW|1|t"]


def test_a_failed_open_list_read_refuses(world):
    world.data["open_issues"] = numbered(3)
    proc = world.run("sweep", env={"FAKE_FAIL_OPEN": "1"})
    assert proc.returncode == 2
    assert lines(proc, "INSTRUMENT")


def test_inbox_shows_this_lanes_directives_and_queue(world):
    world.data["comments"]["500"] = [
        act(2, "register", agent="co-a", lane="a"),
        act(3, "directive", "take #11 before #10", lane="a"),
        act(4, "directive", "for lane b only", lane="b"),
        act(5, "directive", "hold every merge until 23:00", lane="all"),
    ]
    world.data["open_issues"] = [
        {"number": 10, "title": "p2", "labels": label("P2", "ready", "lane:a"), "createdAt": NOW},
        {"number": 11, "title": "p1", "labels": label("P1", "ready", "lane:a"), "createdAt": NOW},
        {"number": 12, "title": "held", "labels": label("P0", "ready", "lane:a", "held"), "createdAt": NOW},
        {"number": 13, "title": "taken", "labels": label("P0", "ready", "lane:a"), "createdAt": NOW},
        {"number": 14, "title": "other lane", "labels": label("P0", "ready", "lane:b"), "createdAt": NOW},
    ]
    world.data["open_prs"] = [{"number": 30, "title": "t", "isDraft": True, "labels": label("lane:a"),
                               "body": "Closes #13", "createdAt": NOW}]
    world.run("ack", "0", "--lane", "a")
    proc = world.run("inbox", "--lane", "a")
    assert proc.returncode == 0, proc.stdout + proc.stderr
    assert [l.split("|")[1] for l in lines(proc, "DIRECTIVE")] == ["3", "5"]
    assert lines(proc, "QUEUE") == ["QUEUE|11|P1|p1", "QUEUE|10|P2|p2"]
    assert lines(proc, "SEAT") == ["SEAT|a|co-a[r|m:e]@box"]
    assert lines(proc, "MARK") == ["MARK|5"]
    assert len(lines(world.run("inbox", "--lane", "a"), "DIRECTIVE")) == 2
    world.run("ack", "5", "--lane", "a")
    assert lines(world.run("inbox", "--lane", "a"), "DIRECTIVE") == []


def rotated(world):
    world.data["issues"]["500"]["state"] = "CLOSED"
    world.data["issues"]["501"] = board_issue(501)
    world.data["issues"]["501"]["body"] += "\nPrevious board: #500\n"


def test_inbox_says_rotated_until_the_seat_registers_here(world):
    me = {"AOS_AGENT": "co-a[r|m:e]@box"}
    world.data["comments"]["500"] = [act(2, "register", agent="co-a", lane="a")]
    world.run("inbox", "--lane", "a", env=me)
    rotated(world)
    world.data["comments"]["501"] = []
    assert lines(world.run("inbox", "--lane", "a", env=me), "ROTATED") == ["ROTATED|500|501"]
    assert lines(world.run("inbox", "--lane", "a", env=me), "ROTATED") == ["ROTATED|500|501"]
    world.data["comments"]["501"] = [act(9, "register", agent="co-a", lane="a")]
    assert lines(world.run("inbox", "--lane", "a", env=me), "ROTATED") == []


def test_a_directive_posted_late_to_the_old_board_still_reaches_the_lane(world):
    world.run("ack", "0", "--lane", "a")
    world.data["comments"]["500"] = [act(3, "directive", "first", lane="a")]
    world.run("ack", "3", "--lane", "a")
    world.data["comments"]["500"].append(act(5, "directive", "late, before open", lane="a"))
    rotated(world)
    world.data["comments"]["501"] = [act(7, "directive", "new board", lane="a")]
    assert [l.split("|")[1] for l in lines(world.run("inbox", "--lane", "a"), "DIRECTIVE")] == ["5", "7"]


def test_a_new_seat_does_not_replay_the_days_directives(world):
    world.data["comments"]["500"] = [act(3, "directive", "stand down", lane="all")]
    proc = world.run("inbox", "--lane", "a", env={"AOS_AGENT": "fresh[r|m:e]@box"})
    assert lines(proc, "DIRECTIVE") == []
    assert lines(proc, "MARK") == ["MARK|3"]


def test_open_refuses_a_second_board_the_same_day(world):
    proc = world.run("open")
    assert proc.returncode == 1
    assert proc.stdout.startswith("REFUSED|board #500 was opened today")
    assert world.writes() == []


def test_open_rotates_reports_and_carries_the_plan(world):
    world.data["issues"]["500"]["createdAt"] = "2026-11-12T08:00:00Z"
    world.data["next"] = 501
    world.data["merged"] = [{"number": 40, "title": "landed", "labels": label("lane:a")}]
    world.data["comments"]["500"] = [act(3, "lane-report", "merged #40\nfollowups: #41, #42",
                                         agent="co-a", lane="a")]
    proc = world.run("open")
    assert proc.returncode == 0, proc.stdout + proc.stderr
    assert proc.stdout.strip() == "BOARD|501|opened=2026-11-13|previous=500"
    create, report, close = world.writes()
    assert create["title"] == "Active board 2026-11-13"
    assert "Previous board: #500" in create["create"]
    assert create["create"].rstrip().endswith("## Plan\n\nlane a: bugs")
    assert report["comment"] == "500"
    assert "- #40 landed [lane:a]" in report["body"]
    assert "- lane a: #41, #42" in report["body"]
    assert report["body"].rstrip().endswith("Next board: #501")
    assert close == {"close": "500"}
    assert (world.home / "active-board").read_text() == "501\n"


def test_open_with_no_board_creates_one(world):
    world.data["issues"] = {}
    world.data["next"] = 600
    proc = world.run("open")
    assert proc.stdout.strip() == "BOARD|600|opened=2026-11-13|previous=none"
    (create,) = world.writes()
    assert "Previous board: none" in create["create"]


def test_plan_replaces_the_plan_and_beats(world, tmp_path):
    plan = tmp_path / "plan.md"
    plan.write_text("lane a: #10 then #11\n")
    proc = world.run("plan", "--file", str(plan), now="2026-11-13T22:05:00Z")
    assert proc.returncode == 0, proc.stdout + proc.stderr
    (edit,) = world.writes()
    assert edit["edit"] == "500"
    assert edit["body"].startswith("<!-- board heartbeat=2026-11-13T22:05:00Z -->\n")
    assert edit["body"].rstrip().endswith("## Plan\n\nlane a: #10 then #11")
    assert "lane a: bugs" not in edit["body"]


def test_candidates_leave_out_scheduled_and_unschedulable_work(world):
    world.data["open_issues"] = [
        {"number": 1, "title": "p2 bug", "labels": label("P2", "bug", "pipeline"), "createdAt": NOW},
        {"number": 2, "title": "p1 chore", "labels": label("P1", "chore"), "createdAt": NOW},
        {"number": 3, "title": "ready", "labels": label("P0", "ready", "lane:a"), "createdAt": NOW},
        {"number": 4, "title": "gated", "labels": label("P2", "trigger-gated"), "createdAt": NOW},
        {"number": 5, "title": "design", "labels": label("P2", "enhancement", "design-wanted"), "createdAt": NOW},
        {"number": 6, "title": "taken", "labels": label("P2", "bug"), "createdAt": NOW},
        {"number": 7, "title": "untriaged", "labels": [], "createdAt": NOW},
    ]
    world.data["open_prs"] = [{"number": 30, "title": "t", "isDraft": True, "labels": [],
                               "body": "Fixes #6", "createdAt": NOW}]
    proc = world.run("candidates")
    assert lines(proc, "CANDIDATE") == ["CANDIDATE|2|P1|chore|none|p1 chore",
                                        "CANDIDATE|1|P2|bug|pipeline|p2 bug"]
    assert lines(proc, "DESIGN") == ["DESIGN|5|P2|enhancement|none|taken_by=none|design"]


def test_labels_refuse_a_bad_lane_name(world):
    proc = world.run("labels", "--lanes", "a,Bad")
    assert proc.returncode == 1
    assert world.writes() == []


def test_every_lane_label_gets_a_line(world):
    world.data["labels"] = ["lane:a", "lane:b"]
    world.data["open_issues"] = [{"number": 11, "title": "q", "labels": label("P2", "ready", "lane:b"),
                                  "createdAt": NOW}]
    assert lines(world.run("sweep"), "LANE") == [
        "LANE|a|coordinator=none|thread=none|in_flight=none|queued=0|IDLE",
        "LANE|b|coordinator=none|thread=none|in_flight=none|queued=1|UNSEATED",
    ]


def test_a_rotated_board_keeps_the_previous_roster(world):
    world.data["issues"]["400"] = board_issue(400, state="CLOSED")
    world.data["issues"]["500"]["body"] += "\nPrevious board: #400\n"
    world.data["comments"]["400"] = [act(2, "register", "t3: thread=T-a", agent="co-a", lane="a"),
                                     act(3, "register", agent="co-b", lane="b")]
    world.data["comments"]["500"] = [act(9, "register", agent="co-b2", lane="b")]
    out = lines(world.run("sweep"), "LANE")
    assert [l.startswith(f"LANE|{lane}|coordinator={seat}[") for lane, seat in (("a", "co-a"), ("b", "co-b2"))
            for l in out if l.startswith(f"LANE|{lane}|")] == [True, True]


def test_the_directors_lane_stand_down_clears_a_dead_seat(world):
    world.data["comments"]["500"] = [act(2, "register", agent="co-a", lane="a"),
                                     act(3, "stand-down", agent="someone-else", lane="a")]
    assert "coordinator=co-a" in lines(world.run("sweep"), "LANE")[0]
    dead = {"id": 4, "created_at": NOW,
            "body": tag("stand-down", "dir-1", "a").replace("skill=s", "skill=pr-director") + "\nseat settled"}
    world.data["comments"]["500"].append(dead)
    assert world.run("sweep").stdout.count("LANE|") == 0


def test_a_review_stall_behind_a_busy_lane_says_so(world):
    world.data["open_prs"] = [
        {"number": 20, "title": "x", "isDraft": False, "labels": label("lane:a"), "body": "", "createdAt": NOW},
        {"number": 21, "title": "y", "isDraft": False, "labels": label("lane:a"), "body": "", "createdAt": NOW},
    ]
    world.sweep_out = "PR|20|REVIEW|ready=-\nPR|21|QUIET|ready=-"
    world.run("sweep", now="2026-11-13T22:00:00Z")
    out = world.run("sweep", now="2026-11-13T22:35:00Z")
    assert lines(out, "STALL")[0] == "STALL|20|REVIEW|lane=a|flag_age_m=35|lane_busy=yes"
    world.sweep_out = "PR|20|REVIEW|ready=-\nPR|21|READY|ready=yes"
    out = world.run("sweep", now="2026-11-13T22:36:00Z")
    assert lines(out, "STALL")[0] == "STALL|20|REVIEW|lane=a|flag_age_m=36|lane_busy=no"


def test_a_failed_pr_sweep_keeps_the_stall_clocks(world):
    world.sweep_out = "PR|20|REVIEW|x"
    world.run("sweep", now="2026-11-13T22:00:00Z")
    world.sweep_out = "WATCH-ERROR gh-api-graphql-failed"
    world.run("sweep", now="2026-11-13T22:20:00Z")
    world.sweep_out = "PR|20|REVIEW|x"
    assert lines(world.run("sweep", now="2026-11-13T22:31:00Z"), "STALL") == [
        "STALL|20|REVIEW|lane=none|flag_age_m=31|lane_busy=no"]


def test_a_failed_primary_guard_is_not_a_failed_forge_read(world):
    # pr-sweep.sh prints this when primary-dirty.sh fails; its PR lines still come from a good read
    world.sweep_out = "PR|20|REVIEW|x"
    world.run("sweep", now="2026-11-13T22:00:00Z")
    world.sweep_out = "WATCH-ERROR primary-dirty-failed rc=2 PRIMARY|ERROR|boom\nPR|20|TIMEOUT|x"
    proc = world.run("sweep", now="2026-11-13T22:20:00Z")
    assert (proc.returncode, lines(proc, "INSTRUMENT")) == (0, [])
    assert lines(proc, "FLAG") == ["FLAG|20|TIMEOUT|lane=none|flag_age_m=0"]


def test_a_collision_across_lanes_prints_once(world):
    world.data["open_prs"] = [
        {"number": 20, "title": "x", "isDraft": False, "labels": label("lane:a"), "body": "", "createdAt": NOW},
        {"number": 21, "title": "y", "isDraft": False, "labels": label("lane:b"), "body": "", "createdAt": NOW},
    ]
    world.stub("collide.sh", "COLLIDE|20|21|1|a.py\nFILES|20|4\nFILES|21|2\nORDER|20,21")
    first = world.run("sweep")
    assert lines(first, "COLLIDE") == ["COLLIDE|20|21|1|a.py|lanes=a,b|files=4,2"]
    assert lines(world.run("sweep"), "COLLIDE") == []


def test_refs_reads_every_issue_in_a_list(world):
    world.data["open_issues"] = [{"number": n, "title": "t", "labels": label("P2", "bug"), "createdAt": NOW}
                                 for n in (1, 2, 3)]
    world.data["open_prs"] = [{"number": 30, "title": "t", "isDraft": True, "labels": [],
                               "body": "Closes #1, #2 and #3", "createdAt": NOW}]
    assert lines(world.run("candidates"), "CANDIDATE") == []


def test_open_creates_nothing_when_the_report_read_fails(world):
    world.data["issues"]["500"]["createdAt"] = "2026-11-12T08:00:00Z"
    proc = world.run("open", env={"FAKE_FAIL_SEARCH": "1"})
    assert proc.returncode == 2
    assert world.writes() == []


def rows(n, start=1):
    return [{"number": i, "title": f"t{i}", "labels": []} for i in range(start, start + n)]


def rotate(world):
    world.data["issues"]["500"]["createdAt"] = "2026-11-12T08:00:00Z"
    world.data["next"] = 501
    proc = world.run("open")
    assert proc.returncode == 0, proc.stdout + proc.stderr
    report = next(w for w in world.writes() if w.get("comment") == "500")["body"]
    return report, [r["count"] for r in world.reads() if "count" in r]


def test_a_short_board_reports_its_lists_without_a_search_count(world):
    world.data["merged"], world.data["closed"], world.data["opened"] = rows(199), rows(299), rows(299)
    report, searches = rotate(world)
    assert searches == []
    assert "### Merged (199)\n" in report
    assert "### Issues closed (299)\n" in report and "### Issues opened (299)\n" in report


def test_a_list_exactly_at_its_limit_rotates_and_counts_true(world):
    world.data["merged"] = rows(200)
    report, searches = rotate(world)
    assert searches == ["repo:acme/w is:pr is:merged merged:>=2026-11-12T08:00:00Z"]
    assert "### Merged (200)\n" in report
    assert "- #200 t200" in report


def test_a_list_over_its_limit_rotates_with_the_true_count(world):
    world.data["merged"], world.data["closed"], world.data["opened"] = rows(200), rows(300), rows(300)
    world.data["totals"] = {"merged": 241, "closed": 512, "opened": 301}
    report, searches = rotate(world)
    assert "### Merged (241; 200 listed, the rest truncated)" in report
    assert "### Issues closed (512; 300 listed, the rest truncated)" in report
    assert "### Issues opened (301; 300 listed, the rest truncated)" in report
    assert all(q.startswith("repo:acme/w is:issue") and '-label:"active-board"' in q for q in searches[1:])


def test_a_failed_search_count_creates_nothing(world):
    world.data["issues"]["500"]["createdAt"] = "2026-11-12T08:00:00Z"
    world.data["merged"] = rows(200)
    proc = world.run("open", env={"FAKE_FAIL_COUNT": "1"})
    assert proc.returncode == 2
    assert "INSTRUMENT|" in proc.stdout and "search down" in proc.stdout
    assert world.writes() == []


@pytest.mark.parametrize("count", ["null false", "", "12 null"])
def test_a_count_that_is_no_number_is_an_instrument_exit(world, count):
    world.data["issues"]["500"]["createdAt"] = "2026-11-12T08:00:00Z"
    world.data["merged"], world.data["totals"] = rows(200), {"merged": count}
    proc = world.run("open")
    assert proc.returncode == 2 and "Traceback" not in proc.stderr
    assert lines(proc, "INSTRUMENT")[0].startswith("INSTRUMENT|search count returned")
    assert world.writes() == []


def test_the_issue_searches_leave_out_the_board_label(world):
    rotate(world)
    searches = {r["list"]: r["search"] for r in world.reads() if "list" in r}
    assert searches["closed"] == 'closed:>=2026-11-12T08:00:00Z -label:"active-board"'
    assert searches["all"] == 'created:>=2026-11-12T08:00:00Z -label:"active-board"'


def test_a_timed_out_count_rotates_and_says_at_least(world):
    world.data["merged"], world.data["totals"], world.data["incomplete"] = rows(200), {"merged": 150}, True
    report, _ = rotate(world)
    assert "### Merged (at least 200; 200 listed, the rest may be truncated)" in report


def test_show_plan_prints_the_plan(world):
    proc = world.run("show", "--plan")
    assert proc.stdout.splitlines()[1:] == ["PLAN|500", "lane a: bugs"]


A = {"AOS_AGENT": "co-a[r|m:e]@box", "T3CODE_THREAD_ID": "T-a"}
B = {"AOS_AGENT": "co-b[r|m:e]@box"}
ADOPTER = {"AOS_AGENT": "adopt-1[r|m:e]@box"}
MERGER = {"AOS_AGENT": "mrg-a[r|m:e]@box"}
C = {"AOS_AGENT": "co-c[r|m:e]@box"}


def test_merge_turn_renews_by_lane_and_releases_by_seat(world):
    assert world.run("merge-turn", "take", "--lane", "a", "--prs", "20", env=A).stdout.strip() == (
        "MERGE-TURN|taken|lane=a")
    busy = world.run("merge-turn", "take", "--lane", "b", env=B)
    assert busy.returncode == 1
    assert busy.stdout.strip() == "MERGE-TURN|busy|lane=a|agent=co-a[r|m:e]@box|age_m=0|queued=1"
    # A seat of the holder's lane (the merger) renews, whatever its signature; the holder stays.
    assert world.run("merge-turn", "take", "--lane", "a", "--prs", "21", env=MERGER).stdout.strip() == (
        "MERGE-TURN|taken|lane=a")
    assert world.run("merge-turn", "release", "--lane", "a", env=MERGER).returncode == 1
    assert world.run("merge-turn", "show").stdout.splitlines() == [
        "MERGE-TURN|held|lane=a|agent=co-a[r|m:e]@box|thread=T-a|prs=20,21|age_m=0|stale=no|free=no",
        "MERGE-QUEUE|1|lane=b|agent=co-b[r|m:e]@box|prs=none|age_m=0"]
    assert world.run("merge-turn", "release", "--lane", "a", env=A).stdout.strip() == (
        "MERGE-TURN|released|lane=a|to=b")
    assert world.run("merge-turn", "take", "--lane", "b", env=B).stdout.strip() == "MERGE-TURN|taken|lane=b"
    assert world.run("merge-turn", "show").stdout.splitlines()[1] == "MERGE-QUEUE|none"


def test_a_renewal_refreshes_the_turns_clock(world):
    world.run("merge-turn", "take", "--lane", "a", "--prs", "20", env=A, now="2026-11-13T20:30:00Z")
    world.run("merge-turn", "take", "--lane", "a", env=MERGER, now="2026-11-13T21:50:00Z")
    assert "|age_m=10|stale=no" in world.run("merge-turn", "show").stdout
    assert world.run("merge-turn", "take", "--lane", "b", env=B).returncode == 1


def test_a_turn_whose_prs_all_landed_frees_after_the_grace(world):
    world.run("merge-turn", "take", "--lane", "a", "--prs", "20,21", env=A, now="2026-11-13T21:30:00Z")
    world.data["pr_state"] = {"20": "MERGED"}
    assert world.run("merge-turn", "take", "--lane", "b", env=B).returncode == 1
    world.data["pr_state"] = {"20": "MERGED", "21": "CLOSED"}
    world.data["pr_closed"] = {"20": "2026-11-13T21:20:00Z", "21": "2026-11-13T21:30:00Z"}
    # Inside the grace a live merger renews with its next PR: the turn must not free under it.
    assert world.run("merge-turn", "take", "--lane", "b", env=B, now="2026-11-13T21:40:00Z").returncode == 1
    assert "|stale=no|free=yes" in world.run("merge-turn", "show", now="2026-11-13T21:45:00Z").stdout
    assert world.run("merge-turn", "take", "--lane", "b", env=B, now="2026-11-13T21:45:00Z").stdout.strip() == (
        "MERGE-TURN|taken|lane=b")


def test_a_land_slower_than_the_grace_keeps_the_live_turn(world):
    """The review's replay: take 1899,1898; land 1899 and renew with 1898; 1898 takes 20 minutes. The grace
    runs from that merge, not from the renewal, so the merger's renew for 1900 still finds its turn."""
    world.run("merge-turn", "take", "--lane", "a", "--prs", "1899,1898", env=A, now="2026-11-13T21:00:00Z")
    world.data["pr_state"] = {"1899": "MERGED"}
    world.data["pr_closed"] = {"1899": "2026-11-13T21:05:00Z"}
    renew = ("merge-turn", "take", "--lane", "a", "--renew")
    assert world.run(*renew, "--prs", "1898", env=MERGER, now="2026-11-13T21:05:00Z").returncode == 0
    world.data["pr_state"]["1898"] = "MERGED"
    world.data["pr_closed"]["1898"] = "2026-11-13T21:25:00Z"
    assert world.run("merge-turn", "take", "--lane", "b", env=B, now="2026-11-13T21:26:00Z").stdout.startswith(
        "MERGE-TURN|busy|lane=a|")
    assert world.run(*renew, "--prs", "1900", env=MERGER, now="2026-11-13T21:26:00Z").stdout.strip() == (
        "MERGE-TURN|taken|lane=a")
    assert world.run("merge-turn", "take", "--lane", "b", env=B, now="2026-11-13T21:50:00Z").returncode == 1


def test_a_merger_renew_never_takes_a_lost_turn(world):
    renew = ("merge-turn", "take", "--lane", "a", "--renew", "--prs", "21")
    assert world.run(*renew, env=MERGER).stdout.strip() == "MERGE-TURN|lost|lane=a|now=free"
    assert world.run("merge-turn", "show").stdout.splitlines() == ["MERGE-TURN|free", "MERGE-QUEUE|none"]
    world.run("merge-turn", "take", "--lane", "b", env=B)
    lost = world.run(*renew, env=MERGER)
    assert lost.returncode == 1 and lost.stdout.strip() == "MERGE-TURN|lost|lane=a|now=lane=b"
    assert world.run("merge-turn", "show").stdout.splitlines()[1] == "MERGE-QUEUE|none"


def test_a_renewal_adds_prs_so_the_turn_waits_for_them(world):
    world.run("merge-turn", "take", "--lane", "a", "--prs", "20", env=A, now="2026-11-13T21:00:00Z")
    world.data["pr_state"] = {"20": "MERGED"}
    world.run("merge-turn", "take", "--lane", "a", "--prs", "21", env=MERGER, now="2026-11-13T21:01:00Z")
    assert world.run("merge-turn", "take", "--lane", "b", env=B).returncode == 1
    assert "|prs=20,21|" in world.run("merge-turn", "show").stdout


def test_the_grace_is_env_overridable(world):
    world.run("merge-turn", "take", "--lane", "a", "--prs", "20", env=A, now="2026-11-13T21:55:00Z")
    world.data["pr_state"] = {"20": "MERGED"}
    assert world.run("merge-turn", "take", "--lane", "b", env=B).returncode == 1
    assert world.run("merge-turn", "take", "--lane", "b", env={**B, "AOS_MERGE_TURN_GRACE_M": "5"}).returncode == 0


def test_a_free_turn_goes_to_the_queues_head_first_come_first_served(world):
    world.run("merge-turn", "take", "--lane", "a", env=A)
    world.run("merge-turn", "take", "--lane", "b", "--prs", "30", env=B, now="2026-11-13T22:01:00Z")
    world.run("merge-turn", "take", "--lane", "c", env=C, now="2026-11-13T22:02:00Z")
    # Once per lane: a repeat keeps its place and adds its PRs.
    again = world.run("merge-turn", "wait", "--lane", "b", "--prs", "31", "--timeout-m", "0", env=B,
                      now="2026-11-13T22:03:00Z")
    assert again.stdout.strip().endswith("|queued=1")
    assert world.run("merge-turn", "show", now="2026-11-13T22:03:00Z").stdout.splitlines()[1:] == [
        "MERGE-QUEUE|1|lane=b|agent=co-b[r|m:e]@box|prs=30,31|age_m=0",
        "MERGE-QUEUE|2|lane=c|agent=co-c[r|m:e]@box|prs=none|age_m=1"]
    world.run("merge-turn", "release", env=A)
    assert world.run("merge-turn", "take", "--lane", "c", env=C).returncode == 1
    assert world.run("merge-turn", "take", "--lane", "b", env=B).stdout.strip() == "MERGE-TURN|taken|lane=b"
    assert "|prs=30,31|" in world.run("merge-turn", "show").stdout
    world.run("merge-turn", "release", env=B)
    assert world.run("merge-turn", "take", "--lane", "c", env=C).stdout.strip() == "MERGE-TURN|taken|lane=c"


def test_a_main_red_fix_queues_ahead_of_unflagged_lanes(world):
    # #29: a red main blocks every lane; the lane with the fix goes first.
    world.run("merge-turn", "take", "--lane", "a", env=A)
    world.run("merge-turn", "take", "--lane", "b", env=B, now="2026-11-13T22:01:00Z")
    busy = world.run("merge-turn", "take", "--lane", "c", "--prs", "40", "--main-red-fix", env=C,
                     now="2026-11-13T22:02:00Z")
    assert busy.returncode == 1, "the flag never takes a held turn from its holder"
    assert busy.stdout.strip().endswith("|queued=1")
    assert world.run("merge-turn", "show", now="2026-11-13T22:02:00Z").stdout.splitlines()[1:] == [
        "MERGE-QUEUE|1|lane=c|agent=co-c[r|m:e]@box|prs=40|age_m=0|p0=main-red-fix",
        "MERGE-QUEUE|2|lane=b|agent=co-b[r|m:e]@box|prs=none|age_m=1"]
    assert world.run("merge-turn", "release", env=A).stdout.strip() == "MERGE-TURN|released|lane=a|to=c"


def test_main_red_fixes_keep_first_come_first_served_among_themselves(world):
    world.run("merge-turn", "take", "--lane", "a", env=A)
    world.run("merge-turn", "take", "--lane", "b", "--main-red-fix", env=B)
    world.run("merge-turn", "take", "--lane", "c", "--main-red-fix", env=C)
    world.run("merge-turn", "take", "--lane", "d", env={"AOS_AGENT": "co-d[r|m:e]@box"})
    assert [l.split("|")[2] for l in lines(world.run("merge-turn", "show"), "MERGE-QUEUE")] == [
        "lane=b", "lane=c", "lane=d"]


def test_a_repeat_that_adds_the_flag_moves_the_lane_up(world):
    world.run("merge-turn", "take", "--lane", "a", env=A)
    world.run("merge-turn", "take", "--lane", "b", env=B)
    world.run("merge-turn", "take", "--lane", "c", "--prs", "40", env=C)
    again = world.run("merge-turn", "wait", "--lane", "c", "--prs", "41", "--main-red-fix", "--timeout-m", "0",
                      env=C)
    assert again.stdout.strip().endswith("|queued=1")
    queue = lines(world.run("merge-turn", "show"), "MERGE-QUEUE")
    assert [l.split("|")[2] for l in queue] == ["lane=c", "lane=b"]
    assert "|prs=40,41|" in queue[0] and queue[0].endswith("|p0=main-red-fix")
    # A later repeat without the flag keeps it.
    world.run("merge-turn", "take", "--lane", "c", env=C)
    assert lines(world.run("merge-turn", "show"), "MERGE-QUEUE")[0].endswith("|p0=main-red-fix")


def test_a_main_red_fix_takes_a_free_turn_ahead_of_an_unflagged_queue(world):
    world.run("merge-turn", "take", "--lane", "a", env=A)
    world.run("merge-turn", "take", "--lane", "b", env=B)
    (world.home / "board" / "merge-turn.json").unlink()  # freed with no pass (a by-hand delete)
    assert world.run("merge-turn", "take", "--lane", "c", "--main-red-fix", env=C).stdout.strip() == (
        "MERGE-TURN|taken|lane=c")
    assert [l.split("|")[2] for l in lines(world.run("merge-turn", "show"), "MERGE-QUEUE")] == ["lane=b"]


DIRECTOR = {"AOS_AGENT": "dir-1[pr-director|m:e]@box", "AOS_SKILL": "pr-director"}


def test_main_red_is_the_directors_mark_and_force_is_the_no_director_path(world):
    # #31: only the director sets and clears it; --force is for a fleet with no live director.
    refused = world.run("main-red", "set", env={**A, "AOS_SKILL": "pr-coordinator"})
    assert refused.returncode == 1 and refused.stdout.startswith("REFUSED|main-red set"), refused.stdout
    assert world.run("main-red", "show").stdout.strip() == "MAIN-RED|clear"
    out = world.run("main-red", "set", "--note", "run 9 red | test_x", env=DIRECTOR, now="2026-11-13T20:00:00Z")
    assert out.stdout.strip() == "MAIN-RED|set|agent=dir-1[pr-director|m:e]@box|age_m=0|note=run 9 red / test_x"
    # A re-set keeps the first time: the age never hides how long main has been red.
    again = world.run("main-red", "set", "--note", "later", env=DIRECTOR, now="2026-11-13T21:00:00Z")
    assert "|age_m=60|note=run 9 red / test_x" in again.stdout, again.stdout
    assert world.run("main-red", "clear", env={**A, "AOS_SKILL": "pr-coordinator"}).returncode == 1
    # --force never sets (#39): the script reads no CI, so only the director marks main red.
    forced = world.run("main-red", "set", "--force", env={**A, "AOS_SKILL": "pr-coordinator"})
    assert forced.returncode == 1 and forced.stdout.startswith("REFUSED|main-red set"), forced.stdout
    cleared = world.run("main-red", "clear", "--force", env={**A, "AOS_SKILL": "pr-coordinator"},
                        now="2026-11-13T22:00:00Z")
    assert cleared.stdout.strip() == "MAIN-RED|cleared|agent=dir-1[pr-director|m:e]@box|was_m=120", cleared.stdout
    assert world.run("main-red", "show").stdout.strip() == "MAIN-RED|clear"


def test_while_main_is_red_a_freed_turn_passes_only_to_a_main_red_fix(world):
    world.run("merge-turn", "take", "--lane", "a", "--prs", "20", env=A)
    world.run("merge-turn", "take", "--lane", "b", env=B)
    world.run("main-red", "set", "--note", "run 9", env=DIRECTOR)
    # The holder's renewal (its merger, between PRs) stops: the turn was not taken for a fix.
    # Its lane goes back into the queue ahead of b, and with no fix waiting the turn frees (#38).
    renew = world.run("merge-turn", "take", "--lane", "a", "--renew", "--prs", "21", env=MERGER)
    assert renew.returncode == 1 and renew.stdout.strip() == "MERGE-TURN|queued|head=none|queued=1|main=red"
    show = world.run("merge-turn", "show").stdout.splitlines()
    assert show[0] == "MERGE-TURN|free", show
    assert show[1] == "MERGE-QUEUE|1|lane=a|agent=co-a[r|m:e]@box|prs=20,21|age_m=0", show
    assert show[-1] == "MAIN-RED|set|agent=dir-1[pr-director|m:e]@box|age_m=0|note=run 9", show
    # The coordinator's release finds no turn of its own to release.
    assert world.run("merge-turn", "release", env=A).stdout.strip() == "MERGE-TURN|free"
    queued = world.run("merge-turn", "take", "--lane", "b", env=B)
    assert queued.returncode == 1 and queued.stdout.strip() == "MERGE-TURN|queued|head=none|queued=2|main=red"
    timeout = world.run("merge-turn", "wait", "--lane", "c", "--timeout-m", "0", env=C)
    assert timeout.returncode == 1 and timeout.stdout.strip().endswith("|main=red"), timeout.stdout
    # The fix takes the free turn ahead of both, and its merger's renewals go on.
    assert world.run("merge-turn", "take", "--lane", "d", "--main-red-fix", env={"AOS_AGENT": "co-d[r|m:e]@box"}
                     ).stdout.strip() == "MERGE-TURN|taken|lane=d"
    assert world.run("merge-turn", "take", "--lane", "d", "--renew", "--prs", "50", env=MERGER).returncode == 0
    busy = world.run("merge-turn", "take", "--lane", "b", env=B)
    assert busy.returncode == 1 and busy.stdout.strip().endswith("|main=red"), busy.stdout
    # Cleared: the queue runs in its normal order again, a first.
    world.run("main-red", "clear", env=DIRECTOR)
    assert world.run("merge-turn", "release", "--force", env=B).stdout.strip() == "MERGE-TURN|released|lane=d|to=a"
    assert world.run("merge-turn", "take", "--lane", "a", env=A).stdout.strip() == "MERGE-TURN|taken|lane=a"
    assert "MAIN-RED" not in world.run("merge-turn", "show").stdout


def test_a_stale_turn_while_main_is_red_frees_rather_than_passing_to_an_unflagged_lane(world):
    world.run("merge-turn", "take", "--lane", "a", env=A, now="2026-11-13T20:00:00Z")
    world.run("merge-turn", "take", "--lane", "b", env=B, now="2026-11-13T21:50:00Z")
    world.run("main-red", "set", env=DIRECTOR, now="2026-11-13T21:55:00Z")
    late = "2026-11-13T22:01:00Z"  # a's turn is stale (120 min)
    out = world.run("merge-turn", "take", "--lane", "b", env=B, now=late)
    assert out.returncode == 1 and out.stdout.strip() == "MERGE-TURN|queued|head=none|queued=1|main=red", out.stdout
    assert world.run("merge-turn", "show", now=late).stdout.splitlines()[0] == "MERGE-TURN|free"


def test_clearing_main_red_passes_a_free_turn_so_a_dead_head_frees_in_minutes(world):
    world.run("merge-turn", "take", "--lane", "a", env=A, now="2026-11-13T20:00:00Z")
    world.run("merge-turn", "take", "--lane", "b", env=B, now="2026-11-13T20:01:00Z")
    world.run("merge-turn", "take", "--lane", "c", env=C, now="2026-11-13T20:02:00Z")
    world.run("main-red", "set", env=DIRECTOR, now="2026-11-13T20:03:00Z")
    world.run("merge-turn", "release", env=A, now="2026-11-13T20:04:00Z")
    out = world.run("main-red", "clear", env=DIRECTOR, now="2026-11-13T20:30:00Z")
    assert out.stdout.strip().endswith("|was_m=27|to=b"), out.stdout
    # b's seat is gone: the pass frees after AOS_MERGE_TURN_TAKE_M, and c gets it.
    assert world.run("merge-turn", "take", "--lane", "c", env=C, now="2026-11-13T20:41:00Z").stdout.strip() == (
        "MERGE-TURN|taken|lane=c")


def test_while_main_is_red_a_dead_flagged_head_frees_in_minutes(world):
    D = {"AOS_AGENT": "co-d[r|m:e]@box"}
    world.run("merge-turn", "take", "--lane", "a", env=A, now="2026-11-13T20:00:00Z")
    world.run("merge-turn", "take", "--lane", "b", "--main-red-fix", env=B, now="2026-11-13T20:01:00Z")
    world.run("merge-turn", "take", "--lane", "d", "--main-red-fix", env=D, now="2026-11-13T20:02:00Z")
    world.run("main-red", "set", env=DIRECTOR, now="2026-11-13T20:03:00Z")
    assert world.run("merge-turn", "release", env=A, now="2026-11-13T20:04:00Z").stdout.strip() == (
        "MERGE-TURN|released|lane=a|to=b")
    # b never takes its pass; d's repeat without the flag still counts, and gets the turn.
    assert world.run("merge-turn", "take", "--lane", "d", env=D, now="2026-11-13T20:15:00Z").stdout.strip() == (
        "MERGE-TURN|taken|lane=d")
    assert world.run("merge-turn", "take", "--lane", "d", "--renew", env=MERGER, now="2026-11-13T20:16:00Z"
                     ).returncode == 0, "a turn passed to a fix keeps the flag for its merger"


def test_while_main_is_red_a_held_turn_passes_to_the_fix_at_once(world):
    # #38 case A: a holds an unflagged turn; the fix lane must not wait out a's grace or stale timeout.
    world.run("merge-turn", "take", "--lane", "a", "--prs", "20", env=A, now="2026-11-13T20:00:00Z")
    world.run("merge-turn", "take", "--lane", "b", env=B, now="2026-11-13T20:01:00Z")
    world.run("merge-turn", "take", "--lane", "c", "--prs", "40", "--main-red-fix", env=C,
              now="2026-11-13T20:02:00Z")
    world.run("main-red", "set", env=DIRECTOR, now="2026-11-13T20:03:00Z")
    out = world.run("merge-turn", "take", "--lane", "a", "--renew", "--prs", "21", env=MERGER,
                    now="2026-11-13T20:04:00Z")
    assert out.returncode == 1 and out.stdout.strip() == "MERGE-TURN|queued|head=c|queued=1|main=red", out.stdout
    assert "|main-red-fix" not in out.stdout, "the line gives the holder no flag hint (#39)"
    show = world.run("merge-turn", "show", now="2026-11-13T20:04:00Z").stdout.splitlines()
    assert show[0].startswith("MERGE-TURN|held|lane=c|") and "|prs=40|" in show[0], show
    assert [l.split("|")[2] for l in show if l.startswith("MERGE-QUEUE|")] == ["lane=a", "lane=b"], show
    assert world.run("merge-turn", "take", "--lane", "c", env=C, now="2026-11-13T20:05:00Z").stdout.strip() == (
        "MERGE-TURN|taken|lane=c")
    # A take with the flag on a later repeat is the way a holder of the fix keeps its turn.
    assert world.run("merge-turn", "take", "--lane", "c", "--renew", env=MERGER, now="2026-11-13T20:06:00Z"
                     ).returncode == 0


def test_while_main_is_red_a_head_passed_just_before_the_mark_keeps_its_place(world):
    # #38 case B: the turn passed to unflagged b just before `set`; b's take is refused,
    # b goes back to the front of the unflagged queue, and the turn frees at once.
    world.run("merge-turn", "take", "--lane", "a", env=A, now="2026-11-13T20:00:00Z")
    world.run("merge-turn", "take", "--lane", "b", env=B, now="2026-11-13T20:01:00Z")
    world.run("merge-turn", "take", "--lane", "c", env=C, now="2026-11-13T20:02:00Z")
    assert world.run("merge-turn", "release", env=A, now="2026-11-13T20:03:00Z").stdout.strip().endswith("|to=b")
    world.run("main-red", "set", env=DIRECTOR, now="2026-11-13T20:04:00Z")
    out = world.run("merge-turn", "take", "--lane", "b", env=B, now="2026-11-13T20:05:00Z")
    assert out.returncode == 1 and out.stdout.strip() == "MERGE-TURN|queued|head=none|queued=1|main=red", out.stdout
    assert world.run("merge-turn", "show", now="2026-11-13T20:05:00Z").stdout.splitlines()[0] == "MERGE-TURN|free"
    # A fix arriving now takes the free turn without waiting AOS_MERGE_TURN_TAKE_M.
    D = {"AOS_AGENT": "co-d[r|m:e]@box"}
    assert world.run("merge-turn", "take", "--lane", "d", "--main-red-fix", env=D, now="2026-11-13T20:06:00Z"
                     ).stdout.strip() == "MERGE-TURN|taken|lane=d"
    assert [l.split("|")[2] for l in lines(world.run("merge-turn", "show", now="2026-11-13T20:06:00Z"),
                                           "MERGE-QUEUE")] == ["lane=b", "lane=c"]


def test_clearing_main_red_takes_the_flag_off_the_turn_and_the_queue(world):
    # #38: the flag lasts one red episode. After `clear`, the lane that held the fix
    # is no fix lane for the next mark, and its queued repeat no longer jumps ahead.
    D = {"AOS_AGENT": "co-d[r|m:e]@box"}
    world.run("main-red", "set", env=DIRECTOR, now="2026-11-13T20:00:00Z")
    world.run("merge-turn", "take", "--lane", "a", "--main-red-fix", env=A, now="2026-11-13T20:01:00Z")
    world.run("merge-turn", "take", "--lane", "b", env=B, now="2026-11-13T20:02:00Z")
    world.run("merge-turn", "take", "--lane", "d", "--main-red-fix", env=D, now="2026-11-13T20:03:00Z")
    assert lines(world.run("merge-turn", "show", now="2026-11-13T20:03:00Z"), "MERGE-QUEUE")[0].endswith(
        "|p0=main-red-fix")
    world.run("main-red", "clear", env=DIRECTOR, now="2026-11-13T20:04:00Z")
    assert "p0" not in json.loads((world.home / "board" / "merge-turn.json").read_text())
    assert [l.split("|")[2] for l in lines(world.run("merge-turn", "show", now="2026-11-13T20:04:00Z"),
                                           "MERGE-QUEUE")] == ["lane=d", "lane=b"]
    assert "p0=" not in world.run("merge-turn", "show", now="2026-11-13T20:04:00Z").stdout
    # a renews without the flag after clear; main goes red again: a's renewal is refused.
    assert world.run("merge-turn", "take", "--lane", "a", "--renew", "--prs", "30", env=MERGER,
                     now="2026-11-13T20:05:00Z").returncode == 0
    world.run("main-red", "set", env=DIRECTOR, now="2026-11-13T20:06:00Z")
    out = world.run("merge-turn", "take", "--lane", "a", "--renew", "--prs", "31", env=MERGER,
                    now="2026-11-13T20:07:00Z")
    assert out.returncode == 1 and out.stdout.strip().endswith("|main=red"), out.stdout
    # d's old flag came off too: its repeat without the flag does not count as the fix.
    again = world.run("merge-turn", "take", "--lane", "d", env=D, now="2026-11-13T20:08:00Z")
    assert again.returncode == 1 and again.stdout.strip().endswith("|main=red"), again.stdout


def test_a_flag_set_with_no_mark_does_not_outlive_its_batch(world):
    # #38 review: a lane flags its fix before any mark; its coordinator's new take
    # without the flag drops it, and a clear with no mark strips it too.
    world.run("merge-turn", "take", "--lane", "a", "--main-red-fix", env=A, now="2026-11-13T20:00:00Z")
    assert json.loads((world.home / "board" / "merge-turn.json").read_text())["p0"] is True
    assert world.run("merge-turn", "take", "--lane", "a", "--renew", env=MERGER, now="2026-11-13T20:01:00Z"
                     ).returncode == 0
    assert json.loads((world.home / "board" / "merge-turn.json").read_text())["p0"] is True, "--renew keeps it"
    world.run("merge-turn", "take", "--lane", "a", "--prs", "30", env=A, now="2026-11-13T20:02:00Z")
    assert "p0" not in json.loads((world.home / "board" / "merge-turn.json").read_text()), "a new batch drops it"
    world.run("main-red", "set", env=DIRECTOR, now="2026-11-13T20:03:00Z")
    out = world.run("merge-turn", "take", "--lane", "a", "--renew", env=MERGER, now="2026-11-13T20:04:00Z")
    assert out.returncode == 1 and out.stdout.strip().endswith("|main=red"), out.stdout


def test_while_main_is_red_a_take_without_the_flag_keeps_the_fix_lanes_flag(world):
    # More PRs for the same fix: the coordinator's take without the flag must not
    # drop it while the mark is set, or the merger's next renew loses the turn.
    world.run("main-red", "set", env=DIRECTOR, now="2026-11-13T20:00:00Z")
    world.run("merge-turn", "take", "--lane", "a", "--prs", "30", "--main-red-fix", env=A, now="2026-11-13T20:01:00Z")
    assert world.run("merge-turn", "take", "--lane", "a", "--prs", "31", env=A, now="2026-11-13T20:02:00Z"
                     ).stdout.strip() == "MERGE-TURN|taken|lane=a"
    assert json.loads((world.home / "board" / "merge-turn.json").read_text())["p0"] is True
    assert world.run("merge-turn", "take", "--lane", "a", "--renew", env=MERGER, now="2026-11-13T20:03:00Z"
                     ).stdout.strip() == "MERGE-TURN|taken|lane=a"


def test_a_clear_with_no_mark_set_still_strips_the_flag(world):
    world.run("merge-turn", "take", "--lane", "a", "--main-red-fix", env=A, now="2026-11-13T20:00:00Z")
    world.run("merge-turn", "take", "--lane", "b", "--main-red-fix", env=B, now="2026-11-13T20:01:00Z")
    assert world.run("main-red", "clear", env=DIRECTOR, now="2026-11-13T20:02:00Z").stdout.strip() == "MAIN-RED|clear"
    assert "p0" not in json.loads((world.home / "board" / "merge-turn.json").read_text())
    assert "p0=" not in world.run("merge-turn", "show", now="2026-11-13T20:02:00Z").stdout
    world.run("main-red", "set", env=DIRECTOR, now="2026-11-13T20:03:00Z")
    out = world.run("merge-turn", "take", "--lane", "a", "--renew", env=MERGER, now="2026-11-13T20:04:00Z")
    assert out.returncode == 1 and out.stdout.strip() == "MERGE-TURN|queued|head=none|queued=1|main=red", out.stdout


def test_a_free_turn_with_a_queue_refuses_another_lane(world):
    world.run("merge-turn", "take", "--lane", "a", env=A)
    world.run("merge-turn", "take", "--lane", "b", env=B)
    (world.home / "board" / "merge-turn.json").unlink()  # freed with no pass (a by-hand delete)
    assert world.run("merge-turn", "take", "--lane", "c", env=C).stdout.strip() == (
        "MERGE-TURN|queued|head=b|queued=2")
    assert world.run("merge-turn", "take", "--lane", "b", env=B).returncode == 0
    assert world.run("merge-turn", "show").stdout.splitlines()[1:] == [
        "MERGE-QUEUE|1|lane=c|agent=co-c[r|m:e]@box|prs=none|age_m=0"]


def test_a_stale_turn_passes_to_the_queues_head(world):
    world.run("merge-turn", "take", "--lane", "a", env=A, now="2026-11-13T20:00:00Z")
    world.run("merge-turn", "take", "--lane", "b", env=B, now="2026-11-13T21:00:00Z")
    assert world.run("merge-turn", "take", "--lane", "c", env=C).returncode == 1
    assert world.run("merge-turn", "show").stdout.splitlines() == [
        "MERGE-TURN|held|lane=b|agent=co-b[r|m:e]@box|thread=none|prs=none|age_m=0|stale=no|free=no",
        "MERGE-QUEUE|1|lane=c|agent=co-c[r|m:e]@box|prs=none|age_m=0"]


def test_a_passed_turn_the_head_never_takes_frees_after_the_take_deadline(world):
    world.run("merge-turn", "take", "--lane", "a", env=A, now="2026-11-13T21:00:00Z")
    world.run("merge-turn", "take", "--lane", "b", "--prs", "30", env=B, now="2026-11-13T21:01:00Z")
    world.run("merge-turn", "take", "--lane", "c", env=C, now="2026-11-13T21:02:00Z")
    world.run("merge-turn", "release", env=A, now="2026-11-13T21:05:00Z")  # passes to b, whose seat is dead
    assert json.loads((world.home / "board" / "merge-turn.json").read_text())["passed"] is True
    assert world.run("merge-turn", "take", "--lane", "c", env=C, now="2026-11-13T21:14:00Z").returncode == 1
    assert "|stale=no|free=yes" in world.run("merge-turn", "show", now="2026-11-13T21:15:00Z").stdout
    assert world.run("merge-turn", "take", "--lane", "c", env=C, now="2026-11-13T21:15:00Z").stdout.strip() == (
        "MERGE-TURN|taken|lane=c")


def test_the_heads_take_clears_the_passed_mark(world):
    world.run("merge-turn", "take", "--lane", "a", env=A, now="2026-11-13T21:00:00Z")
    world.run("merge-turn", "take", "--lane", "b", env=B, now="2026-11-13T21:01:00Z")
    world.run("merge-turn", "take", "--lane", "c", env=C, now="2026-11-13T21:02:00Z")
    world.run("merge-turn", "release", env=A, now="2026-11-13T21:05:00Z")
    assert world.run("merge-turn", "take", "--lane", "b", env=B, now="2026-11-13T21:06:00Z").returncode == 0
    assert "passed" not in json.loads((world.home / "board" / "merge-turn.json").read_text())
    assert world.run("merge-turn", "take", "--lane", "c", env=C, now="2026-11-13T21:30:00Z").returncode == 1


def test_a_turn_file_write_leaves_no_temp_file(world):
    world.run("merge-turn", "take", "--lane", "a", env=A)
    world.run("merge-turn", "take", "--lane", "b", env=B)
    assert sorted(p.name for p in (world.home / "board").iterdir() if p.name.endswith(".tmp")) == []


def test_a_stale_request_drops_out_of_the_queue(world):
    world.run("merge-turn", "take", "--lane", "a", env=A, now="2026-11-13T21:30:00Z")
    world.run("merge-turn", "take", "--lane", "b", env=B, now="2026-11-13T19:30:00Z")
    world.run("merge-turn", "take", "--lane", "c", env=C, now="2026-11-13T21:40:00Z")
    assert [l.split("|")[2] for l in lines(world.run("merge-turn", "show"), "MERGE-QUEUE")] == ["lane=c"]
    assert world.run("merge-turn", "release", env=A).stdout.strip() == "MERGE-TURN|released|lane=a|to=c"


def test_a_forced_release_frees_the_dead_holders_turn_to_the_head(world):
    world.run("merge-turn", "take", "--lane", "a", env=A, now="2026-11-13T21:00:00Z")
    world.run("merge-turn", "take", "--lane", "b", env=B, now="2026-11-13T21:30:00Z")
    assert world.run("merge-turn", "release", "--force", env={"AOS_AGENT": "dir-1[r|m:e]@box"}).stdout.strip() == (
        "MERGE-TURN|released|lane=a|to=b")


def test_a_stale_merge_turn_can_be_taken(world):
    world.run("merge-turn", "take", "--lane", "a", env=A, now="2026-11-13T19:00:00Z")
    assert "|stale=yes|free=yes" in world.run("merge-turn", "show").stdout
    assert world.run("merge-turn", "take", "--lane", "b", env=B).stdout.strip() == "MERGE-TURN|taken|lane=b"


def test_the_director_can_free_a_dead_holders_turn(world):
    world.run("merge-turn", "take", "--lane", "a", env=A)
    assert world.run("merge-turn", "release", "--force", env={"AOS_AGENT": "dir-1[r|m:e]@box"}).stdout.strip() == (
        "MERGE-TURN|released|lane=a")


def test_wait_takes_the_turn_once_it_frees(world):
    world.run("merge-turn", "take", "--lane", "a", "--prs", "20", env=A, now="2026-11-13T21:00:00Z")
    world.data["pr_state"] = {"20": "MERGED"}
    proc = world.run("merge-turn", "wait", "--lane", "b", "--timeout-m", "0.05", env={**B, "AOS_MERGE_WAIT_POLL_S": "0"})
    assert proc.stdout.strip() == "MERGE-TURN|taken|lane=b"


def test_wait_gives_up_at_its_timeout(world):
    world.run("merge-turn", "take", "--lane", "a", env=A)
    proc = world.run("merge-turn", "wait", "--lane", "b", "--timeout-m", "0.02", env={**B, "AOS_MERGE_WAIT_POLL_S": "0"})
    assert proc.returncode == 1
    assert proc.stdout.startswith("MERGE-TURN|timeout|MERGE-TURN|busy|lane=a|")


def test_a_ready_pr_waiting_on_another_lanes_turn_is_no_stall(world):
    world.data["open_prs"] = [{"number": 20, "title": "x", "isDraft": False, "labels": label("lane:b"),
                               "body": "", "createdAt": NOW}]
    world.run("merge-turn", "take", "--lane", "a", env=A, now="2026-11-13T21:30:00Z")
    world.sweep_out = "PR|20|READY|ready=yes"
    world.run("sweep", now="2026-11-13T21:30:00Z")
    out = world.run("sweep", now="2026-11-13T22:20:00Z")
    assert lines(out, "FLAG") == ["FLAG|20|READY|lane=b|flag_age_m=50"]
    assert lines(out, "MERGE-TURN")[0].startswith("MERGE-TURN|held|lane=a|")


def test_close_reports_and_closes_a_board(world):
    proc = world.run("close")
    assert proc.stdout.strip() == "CLOSED|500"
    report, close = world.writes()
    assert report["comment"] == "500" and report["body"].startswith("## Report: board #500")
    assert close == {"close": "500"}
    assert not (world.home / "active-board").exists()


def test_a_late_act_on_the_old_board_is_an_event(world):
    world.run("ack", "4")
    world.data["comments"]["500"] = [act(6, "design-done", "#9: spec PR #10", agent="des-1")]
    rotated(world)
    world.data["comments"]["501"] = []
    assert [l.split("|")[2] for l in lines(world.run("sweep"), "EVENT")] == ["design-done"]


def test_the_plan_names_the_lanes(world):
    world.data["issues"]["500"]["body"] = world.data["issues"]["500"]["body"].replace(
        "lane a: bugs", "**Lanes:** a = pipeline · b = confinement")
    world.data["labels"] = ["lane:a", "lane:b", "lane:old"]
    assert [l.split("|")[1] for l in lines(world.run("sweep"), "LANE")] == ["a", "b"]


def test_a_failed_sweep_prints_no_flag_lines(world):
    world.sweep_out = "PR|20|REVIEW|ready=-"
    assert len(lines(world.run("sweep"), "FLAG")) == 1
    world.sweep_out = "PR|20|REVIEW|ready=-\nWATCH-ERROR jq-parse-failed"
    proc = world.run("sweep")
    assert lines(proc, "FLAG") == [] and lines(proc, "STALL") == []
    assert proc.returncode == 2


def test_renewing_the_turn_keeps_its_prs(world):
    world.run("merge-turn", "take", "--lane", "a", "--prs", "20", env=A)
    world.run("merge-turn", "take", "--lane", "a", env=A)
    assert "|prs=20|" in world.run("merge-turn", "show").stdout


def test_a_ready_pr_outside_the_turns_batch_is_no_stall_in_the_same_lane(world):
    world.data["open_prs"] = [
        {"number": 20, "title": "x", "isDraft": False, "labels": label("lane:a"), "body": "", "createdAt": NOW},
    ]
    world.run("merge-turn", "take", "--lane", "a", "--prs", "21", env=ADOPTER, now="2026-11-13T21:30:00Z")
    world.sweep_out = "PR|20|READY|ready=yes"
    world.run("sweep", now="2026-11-13T21:30:00Z")
    assert lines(world.run("sweep", now="2026-11-13T22:20:00Z"), "FLAG") == ["FLAG|20|READY|lane=a|flag_age_m=50"]


def _board_core():
    import importlib.util

    spec = importlib.util.spec_from_file_location("board_core", SCRIPT.parent / "board_core.py")
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def test_repo_facts_reads_only_value_lines(tmp_path):
    f = tmp_path / ".aos-pr-skills.env"
    f.write_text('# AOS_KINDS="comment"\nAOS_KINDS="bug chore"\nAOS_X="$(cmd)" # trailing\nAOS_EMPTY=""\n')
    assert _board_core().repo_facts(f) == {"AOS_KINDS": ["bug", "chore"], "AOS_EMPTY": []}


def test_board_label_sets_come_from_the_env_file():
    core = _board_core()
    facts = core.repo_facts()
    assert set(facts["AOS_PARKED"]) <= core.NOT_NEW <= core.NOT_CANDIDATE
    assert {*facts["AOS_UNSCHEDULED"], "ready", "held", "design-wanted"} <= core.NOT_CANDIDATE
    assert set(facts["AOS_NOT_AREA"]) < core.NOT_AREA
    assert core.PRIORITIES == tuple(facts["AOS_PRIORITIES"]) and core.PRIORITIES


def test_board_core_outside_a_checkout_says_why(tmp_path, monkeypatch):
    monkeypatch.delenv("AOS_PR_SKILLS_ENV")
    import shutil
    import subprocess
    import sys
    shutil.copy(SCRIPT.parent / "board_core.py", tmp_path / "board_core.py")
    shutil.copy(SCRIPT.parent / "aos_env.py", tmp_path / "aos_env.py")
    proc = subprocess.run([sys.executable, "-c", "import board_core"], cwd=tmp_path,
                          capture_output=True, text=True)
    assert proc.returncode != 0
    assert "not inside a git checkout" in proc.stderr and "Traceback" not in proc.stderr, proc.stderr


# ── thread titles ────────────────────────────────────────────────────────────


def test_title_names_the_role_and_the_subject(world):
    world.data["issues"]["42"] = {**board_issue(42), "title": "Design: grant narrowing", "labels": []}
    world.data["pr_titles"] = {"7": "x" * 80}
    assert lines(world.run("title", "director"), "TITLE") == ["TITLE|mode=template|PR Director"]
    assert lines(world.run("title", "coordinator", "--lane", "ui-kit"), "TITLE") == [
        "TITLE|mode=template|PR Coordinator: Lane: Ui-Kit"]
    assert lines(world.run("title", "designer", "--issue", "42"), "TITLE") == [
        "TITLE|mode=template|PR Designer: #42 Design: grant narrowing"]
    title = lines(world.run("title", "adopter", "--pr", "7"), "TITLE")[0].split("|", 2)[2]
    assert title.startswith("PR Adopter: #7 xxx") and title.endswith("…") and len(title) == 60


def test_a_title_with_a_pipe_or_semicolon_stays_one_field(world):
    world.data["pr_titles"] = {"9": "a | b; c\nd"}
    out = lines(world.run("title", "adopter", "--pr", "9"), "TITLE")
    assert out == ["TITLE|mode=template|PR Adopter: #9 a | b, c d"]
    mode, title = out[0].split("|", 2)[1:]
    assert mode == "mode=template" and ";" not in title


def test_title_refuses_a_missing_subject(world):
    proc = world.run("title", "designer")
    assert proc.returncode == 1 and lines(proc, "TITLE-REFUSED") == ["TITLE-REFUSED|designer needs --issue"]


@pytest.mark.parametrize("mode,code", [("generate", 0), ("haiku", 2)])
def test_title_reports_the_configured_mode(world, tmp_path, mode, code):
    config = tmp_path / "titles.env"
    config.write_text(Path(__file__).with_name("fixture.aos-pr-skills.env").read_text()
                      + f'AOS_THREAD_TITLES="{mode}"\n')
    proc = world.run("title", "director", env={"AOS_PR_SKILLS_ENV": str(config)})
    assert proc.returncode == code, proc.stdout + proc.stderr
    if code == 0:
        assert lines(proc, "TITLE") == ["TITLE|mode=generate|PR Director"]
    else:
        assert lines(proc, "INSTRUMENT")[0].startswith("INSTRUMENT|AOS_THREAD_TITLES is 'haiku'")


def test_every_launch_takes_its_title_from_the_script():
    """A launch template never types a thread title: `board.py title` makes it."""
    skills = Path(__file__).resolve().parents[2]
    for f in (skills / "pr-director" / "references" / "seats.md", skills / "pr-protocol" / "references" / "active-board.md"):
        text = " ".join(f.read_text(encoding="utf-8").split())
        # Scheduled tasks (`Director switch`, `Director resume`) are not seat threads.
        assert not re.search(r"\btitled? `(?!Director (?:switch|resume)`)", text), f  # any literal, not only the old ones
        assert "board.py title" in text, f


def test_the_director_regenerates_its_own_title_once_per_thread():
    """Setup re-runs from step 3 on a later goal: the state-file marker keeps
    `generate` mode from renaming the director's thread twice."""
    skills = Path(__file__).resolve().parents[2]
    setup = (skills / "pr-director" / "SKILL.md").read_text(encoding="utf-8").split("## Setup", 1)[1].split("\n## ", 1)[0]
    step = " ".join(next(s for s in re.split(r"\n(?=\d+\. )", setup) if "regenerate_title" in s).split())
    assert step.startswith("5. Once per thread") and "titled: yes" in step and "skips" in step, step
    assert "\ntitled: " in (skills / "pr-director" / "references" / "seats.md").read_text(encoding="utf-8")


def test_the_compaction_rule_sits_where_claude_code_keeps_it():
    """After a compaction Claude Code re-attaches an invoked skill's first ~5k
    tokens. The director learns of a compaction only from this rule: no hook
    tells it (a skill-frontmatter compaction hook does not fire, #825)."""
    text = (Path(__file__).resolve().parents[2] / "pr-director" / "SKILL.md").read_text(encoding="utf-8")
    which = text.split("## Which part to run\n\n", 1)[1].split("\n## ", 1)[0]
    rule = which.split("\n- ", 1)[0]  # the first bullet decides before every other one
    assert rule.startswith("- **After a compaction, run Resume before you act.**"), rule
    assert "compaction summary" in " ".join(rule.split()) and "**Resume**" in rule, rule
    # 3 characters a token undercounts English prose, so the rule ends well inside 5k tokens.
    assert text.index(rule) + len(rule) < 5000 * 3


def test_offboard_labels_the_work_and_the_sweep_skips_it(world):
    proc = world.run("offboard", "21", "40")
    assert lines(proc, "OFFBOARD") == ["OFFBOARD|21", "OFFBOARD|40"]
    assert [w for w in world.writes() if "add-label" in w] == [
        {"add-label": "off-board", "to": "21"}, {"add-label": "off-board", "to": "40"}]
    world.data["open_issues"] = [
        {"number": 40, "title": "kept off", "labels": label("off-board"), "createdAt": NOW},
        {"number": 41, "title": "kept off, ready", "labels": label("P2", "ready", "off-board"), "createdAt": NOW}]
    world.data["open_prs"] = [{"number": 21, "title": "owner's", "isDraft": False, "labels": label("off-board"),
                               "body": "", "createdAt": NOW}]
    world.sweep_out = "PR|21|REVIEW|ready=-"
    out = world.run("sweep", now="2026-11-13T23:00:00Z").stdout
    assert [l for l in out.splitlines() if l.split("|")[0] in ("ORPHAN", "NEW", "UNLANED", "FLAG", "STALL")] == []


def test_a_working_lane_with_under_two_queued_is_queue_low(world):
    world.data["comments"]["500"] = [act(2, "register", agent="co-a", lane="a"),
                                     act(3, "register", agent="co-b", lane="b"),
                                     act(4, "register", agent="co-c", lane="c"),
                                     act(5, "register", agent="co-e", lane="e")]  # e: seated and IDLE
    world.data["open_issues"] = [  # d: one queued, no seat
        {"number": n, "title": "q", "labels": label("P2", "ready", f"lane:{ln}"), "createdAt": NOW}
        for n, ln in ((11, "b"), (12, "c"), (13, "c"), (14, "d"))]
    world.data["open_prs"] = [{"number": 20, "title": "x", "isDraft": True, "labels": label("lane:a"),
                               "body": "", "createdAt": NOW}]
    assert lines(world.run("sweep"), "QUEUE-LOW") == ["QUEUE-LOW|a|queued=0", "QUEUE-LOW|b|queued=1"]


def stack_prs():
    return [
        {"number": 20, "title": "bottom", "isDraft": False, "labels": label("lane:a"), "body": "",
         "createdAt": NOW, "headRefName": "pr/low", "baseRefName": "main"},
        {"number": 22, "title": "top", "isDraft": False, "labels": label("lane:b"), "body": "",
         "createdAt": NOW, "headRefName": "pr/high", "baseRefName": "pr/low"},
    ]


def test_a_lower_stack_pr_waiting_for_review_never_stalls(world):
    world.data["open_prs"] = stack_prs()
    world.sweep_out = "PR|20|REVIEW|ready=-\nPR|22|REVIEW|ready=-"
    world.run("sweep", now="2026-11-13T22:00:00Z")
    out = world.run("sweep", now="2026-11-13T22:40:00Z")
    assert lines(out, "FLAG") == ["FLAG|20|REVIEW|lane=a|flag_age_m=40|stack_top=22"]
    assert lines(out, "STALL") == ["STALL|22|REVIEW|lane=b|flag_age_m=40|lane_busy=no"]


def test_two_prs_of_one_stack_never_collide(world):
    world.data["open_prs"] = stack_prs()
    world.stub("collide.sh", "COLLIDE|20|22|1|a.py\nFILES|20|4\nFILES|22|6\nORDER|22,20")
    assert lines(world.run("sweep"), "COLLIDE") == []


def test_two_siblings_on_one_lower_pr_collide_but_a_chain_does_not(world):
    sibling = {"number": 23, "title": "sibling", "isDraft": False, "labels": label("lane:c"), "body": "",
               "createdAt": NOW, "headRefName": "pr/side", "baseRefName": "pr/low"}
    above_top = {"number": 24, "title": "above", "isDraft": False, "labels": label("lane:c"), "body": "",
                 "createdAt": NOW, "headRefName": "pr/higher", "baseRefName": "pr/high"}
    world.data["open_prs"] = stack_prs() + [sibling, above_top]
    world.stub("collide.sh", "COLLIDE|22|23|1|a.py\nCOLLIDE|20|24|1|a.py\n"
                             "FILES|20|4\nFILES|22|6\nFILES|23|3\nFILES|24|7\nORDER|20,22,23,24")
    assert lines(world.run("sweep"), "COLLIDE") == ["COLLIDE|22|23|1|a.py|lanes=b,c|files=6,3"]


def test_nostart_is_a_stall_at_once(world):
    world.sweep_out = "PR|20|NOSTART|ready=-"
    assert lines(world.run("sweep"), "STALL") == ["STALL|20|NOSTART|lane=none|flag_age_m=0"]


def test_a_nostart_sibling_is_not_a_review_in_flight(world):
    world.data["open_prs"] = [
        {"number": 20, "title": "x", "isDraft": False, "labels": label("lane:a"), "body": "", "createdAt": NOW},
        {"number": 21, "title": "y", "isDraft": True, "labels": label("lane:a"), "body": "", "createdAt": NOW},
    ]
    world.sweep_out = "PR|20|REVIEW|ready=-\nPR|21|NOSTART|ready=-"
    world.run("sweep", now="2026-11-13T22:00:00Z")
    out = world.run("sweep", now="2026-11-13T22:35:00Z")
    assert lines(out, "STALL")[0] == "STALL|20|REVIEW|lane=a|flag_age_m=35|lane_busy=no"


def test_candidates_print_batch_hints_and_the_open_count(world):
    world.data["open_issues"] = [
        {"number": 1, "title": "a", "labels": label("P2", "bug", "pipeline"), "createdAt": NOW},
        {"number": 2, "title": "b", "labels": label("P2", "ready", "lane:x", "pipeline"), "createdAt": NOW},
        {"number": 3, "title": "c", "labels": label("P1", "pipeline"), "createdAt": NOW},
        {"number": 4, "title": "taken", "labels": label("P2", "pipeline"), "createdAt": NOW},
        {"number": 5, "title": "held", "labels": label("P2", "held", "pipeline"), "createdAt": NOW},
        {"number": 6, "title": "alone", "labels": label("P2", "ui"), "createdAt": NOW},
        {"number": 500, "title": "Active board", "labels": label("active-board"), "createdAt": NOW},
    ]
    world.data["open_prs"] = [{"number": 30, "title": "t", "isDraft": True, "labels": [],
                               "body": "Closes #4", "createdAt": NOW}]
    proc = world.run("candidates")
    assert lines(proc, "BATCH") == ["BATCH|pipeline|1,2,3"]
    assert lines(proc, "OPEN") == ["OPEN|6"]


def test_merge_turn_take_answers_by_exit_code_with_clean_lines(world):
    # #2126: a `uv` shim's spinner put a carriage return on stderr ahead of `MERGE-TURN|taken`,
    # and an exact match on the merged output failed. The seats decide by the exit code; the
    # script's own stdout carries no carriage return.
    taken = world.run("merge-turn", "take", "--lane", "a", "--prs", "20", env=A)
    renewed = world.run("merge-turn", "take", "--lane", "a", "--renew", "--prs", "21", env=MERGER)
    busy = world.run("merge-turn", "take", "--lane", "b", env=B)
    lost = world.run("merge-turn", "take", "--lane", "b", "--renew", env=MERGER)
    assert [p.returncode for p in (taken, renewed, busy, lost)] == [0, 0, 1, 1]
    assert taken.stdout == renewed.stdout == "MERGE-TURN|taken|lane=a\n"
    for p in (taken, renewed, busy, lost):
        assert "\r" not in p.stdout, repr(p.stdout)
    assert lost.stdout.startswith("MERGE-TURN|lost|"), lost.stdout


def test_merge_turn_exits_2_on_a_refusal_or_a_crash(world, tmp_path):
    # Exit 1 means busy, queued, lost or timeout: a seat waits on it. A refusal or a crash must not read so.
    refused = world.run("merge-turn", "take")
    assert (refused.returncode, refused.stdout.split("|")[0]) == (2, "REFUSED"), refused.stdout
    home = tmp_path / "broken-home"
    (home / "board").mkdir(parents=True)
    (home / "board" / "merge-turn.json").write_text("{not json")
    crash = world.run("merge-turn", "take", "--lane", "a", env={**A, "AOS_BOARD_HOME": str(home)})
    assert crash.returncode == 2, (crash.stdout, crash.stderr)
    assert crash.stdout.startswith("INSTRUMENT|merge-turn take: "), crash.stdout


def test_the_seats_read_a_take_by_its_exit_code():
    merger = (SKILL.parent / "pr-merger" / "SKILL.md").read_text(encoding="utf-8")
    # The merger passes --lane; pr-merge-land.sh runs the renew and decides by its exit code.
    assert "`--lane <x>`" in merger and "decides by its exit code" in merger and '"turn INSTRUMENT"' in merger
    board_mode = (SKILL.parent / "pr-coordinator" / "references" / "board-mode.md").read_text(encoding="utf-8")
    assert "Decide by its exit code" in board_mode and "2 (`REFUSED` or `INSTRUMENT`)" in board_mode
    harness = (SKILL / "references" / "harness.md").read_text(encoding="utf-8")
    assert "Trim each line before you match it" in harness


def queued_lanes(world):
    return [l.split("|")[2] for l in lines(world.run("merge-turn", "show"), "MERGE-QUEUE")]


def test_leave_takes_a_queued_lane_out_and_prints_the_queue(world):
    # #48: a lane yields its place without editing the queue file by hand.
    world.run("merge-turn", "take", "--lane", "a", env=A)
    world.run("merge-turn", "take", "--lane", "b", env=B)
    world.run("merge-turn", "take", "--lane", "c", env=C)
    left = world.run("merge-turn", "leave", "--lane", "b", env=B)
    assert left.returncode == 0
    assert left.stdout.splitlines()[0] == "MERGE-TURN|left|lane=b"
    assert lines(left, "MERGE-QUEUE")[0].startswith("MERGE-QUEUE|1|lane=c|")
    # The release now passes the turn to c, not to b.
    assert world.run("merge-turn", "release", env=A).stdout.strip() == "MERGE-TURN|released|lane=a|to=c"


def test_leave_when_not_queued_is_a_clear_no_op(world):
    world.run("merge-turn", "take", "--lane", "a", env=A)
    out = world.run("merge-turn", "leave", "--lane", "b", env=B)
    assert out.returncode == 0
    assert out.stdout.splitlines() == ["MERGE-TURN|not-queued|lane=b", "MERGE-QUEUE|none"]


def test_leave_while_holding_the_turn_is_refused(world):
    world.run("merge-turn", "take", "--lane", "a", env=A)
    world.run("merge-turn", "take", "--lane", "b", env=B)
    out = world.run("merge-turn", "leave", "--lane", "a", env=A)
    assert out.returncode == 1
    assert out.stdout.splitlines()[0] == "MERGE-TURN|holding|lane=a|release first"
    assert world.run("merge-turn", "show").stdout.startswith("MERGE-TURN|held|lane=a|")
    # A turn passed to the queue's head and not yet taken is held too.
    world.run("merge-turn", "release", env=A)
    assert world.run("merge-turn", "leave", "--lane", "b", env=B).returncode == 1


def test_leave_and_yield_need_a_lane(world):
    assert world.run("merge-turn", "leave").returncode == 2
    assert world.run("merge-turn", "yield", "--lane", "b").stdout.strip() == "REFUSED|merge-turn yield needs --to"


def test_yield_moves_a_lane_behind_another_and_a_wait_keeps_the_new_place(world):
    world.run("merge-turn", "take", "--lane", "a", env=A)
    world.run("merge-turn", "take", "--lane", "b", env=B)
    world.run("merge-turn", "take", "--lane", "c", env=C)
    world.run("merge-turn", "take", "--lane", "d", env={"AOS_AGENT": "co-d[r|m:e]@box"})
    out = world.run("merge-turn", "yield", "--lane", "b", "--to", "c", env=B)
    assert out.returncode == 0
    assert out.stdout.splitlines()[0] == "MERGE-TURN|yielded|lane=b|to=c|queued=2"
    assert queued_lanes(world) == ["lane=c", "lane=b", "lane=d"]
    # b's running wait polls again: it keeps the place the yield gave it.
    world.run("merge-turn", "wait", "--lane", "b", "--timeout-m", "0", env=B)
    assert queued_lanes(world) == ["lane=c", "lane=b", "lane=d"]
    # Moving up works too: d goes just after c.
    world.run("merge-turn", "yield", "--lane", "d", "--to", "c")
    assert queued_lanes(world) == ["lane=c", "lane=d", "lane=b"]


def test_yield_refusals(world):
    world.run("merge-turn", "take", "--lane", "a", env=A)
    world.run("merge-turn", "take", "--lane", "b", env=B)
    world.run("merge-turn", "take", "--lane", "c", env=C)
    for args, line in [
        (("--lane", "a", "--to", "b"), "MERGE-TURN|holding|lane=a|release first"),
        (("--lane", "x", "--to", "b"), "MERGE-TURN|not-queued|lane=x"),
        (("--lane", "b", "--to", "x"), "MERGE-TURN|not-queued|lane=x"),
        (("--lane", "b", "--to", "b"), "MERGE-TURN|refused|lane=b|to=b|same lane"),
    ]:
        out = world.run("merge-turn", "yield", *args)
        assert out.returncode == 1, args
        assert out.stdout.splitlines()[0] == line
    assert queued_lanes(world) == ["lane=b", "lane=c"]


def test_yield_keeps_main_red_fixes_ahead(world):
    world.run("merge-turn", "take", "--lane", "a", env=A)
    world.run("merge-turn", "take", "--lane", "b", "--main-red-fix", env=B)
    world.run("merge-turn", "take", "--lane", "c", "--main-red-fix", env=C)
    world.run("merge-turn", "take", "--lane", "d", env={"AOS_AGENT": "co-d[r|m:e]@box"})
    world.run("merge-turn", "take", "--lane", "e", env={"AOS_AGENT": "co-e[r|m:e]@box"})
    out = world.run("merge-turn", "yield", "--lane", "b", "--to", "d")
    assert out.returncode == 1
    assert out.stdout.splitlines()[0] == "MERGE-TURN|refused|lane=b|to=d|a main-red fix stays ahead"
    # An unflagged lane behind a flagged one goes behind every flagged one.
    assert world.run("merge-turn", "yield", "--lane", "e", "--to", "b").stdout.splitlines()[0] == (
        "MERGE-TURN|yielded|lane=e|to=b|queued=3")
    assert queued_lanes(world) == ["lane=b", "lane=c", "lane=e", "lane=d"]
    world.run("merge-turn", "yield", "--lane", "b", "--to", "c")
    assert queued_lanes(world) == ["lane=c", "lane=b", "lane=e", "lane=d"]


def beat(world, *extra, now=NOW, lane="a"):
    return world.run("merge-turn", "beat", "--lane", lane, "--prs", "20", "--step", "4b", *extra, now=now)


def test_show_prints_the_holders_land_run(world):
    # #47: the coordinator sees whether its merger's land is alive.
    world.run("merge-turn", "take", "--lane", "a", "--prs", "20", env=A, now="2026-11-13T21:50:00Z")
    assert not lines(world.run("merge-turn", "show"), "LAND")
    assert beat(world, now="2026-11-13T21:59:00Z").returncode == 0
    assert lines(world.run("merge-turn", "show"), "LAND") == ["LAND|lane=a|pr=20|step=4b|state=live|beat_m=1"]
    assert lines(world.run("merge-turn", "show", now="2026-11-13T22:05:00Z"), "LAND") == [
        "LAND|lane=a|pr=20|step=4b|state=dead|beat_m=6"]
    beat(world, "--done", "1", now="2026-11-13T22:05:00Z")
    assert lines(world.run("merge-turn", "show", now="2026-11-13T22:05:00Z"), "LAND") == [
        "LAND|lane=a|pr=20|step=4b|state=done|beat_m=0|rc=1"]


def test_a_dead_land_run_frees_the_turn(world):
    # #47: the land's thread settled and killed it; the PR never merged, so
    # the grace never starts. The turn frees AOS_LAND_DEAD_M after the last beat.
    world.run("merge-turn", "take", "--lane", "a", "--prs", "20", env=A, now="2026-11-13T21:00:00Z")
    world.run("merge-turn", "take", "--lane", "a", "--renew", env=MERGER, now="2026-11-13T21:01:00Z")
    beat(world, now="2026-11-13T21:20:00Z")
    world.run("merge-turn", "take", "--lane", "b", env=B, now="2026-11-13T21:21:00Z")
    assert "|free=no" in world.run("merge-turn", "show", now="2026-11-13T21:29:00Z").stdout
    assert "|free=yes" in world.run("merge-turn", "show", now="2026-11-13T21:30:00Z").stdout
    assert world.run("merge-turn", "take", "--lane", "b", env=B, now="2026-11-13T21:30:00Z").returncode == 0
    # b's fresh turn drops a's old record; b's own record starts empty.
    assert not lines(world.run("merge-turn", "show", now="2026-11-13T21:30:00Z"), "LAND")


def test_a_finished_or_live_land_never_frees_the_turn(world):
    world.run("merge-turn", "take", "--lane", "a", "--prs", "20", env=A, now="2026-11-13T21:00:00Z")
    beat(world, "--done", "1", now="2026-11-13T21:05:00Z")
    assert "|free=no" in world.run("merge-turn", "show").stdout
    beat(world, now="2026-11-13T21:59:00Z")
    assert "|free=no" in world.run("merge-turn", "show").stdout


def test_a_dead_run_after_a_renewal_waits_out_the_renewal(world):
    world.run("merge-turn", "take", "--lane", "a", "--prs", "20", env=A, now="2026-11-13T21:00:00Z")
    beat(world, now="2026-11-13T21:30:00Z")
    world.run("merge-turn", "take", "--lane", "a", env=A, now="2026-11-13T21:55:00Z")
    assert "|free=no" in world.run("merge-turn", "show").stdout


def test_the_sweep_flags_a_held_turn_with_no_land_running(world):
    world.run("merge-turn", "take", "--lane", "a", "--prs", "20", env=A, now="2026-11-13T21:30:00Z")
    assert not [l for l in lines(world.run("sweep", now="2026-11-13T21:45:00Z"), "STALL") if "merge-turn" in l]
    assert [l for l in lines(world.run("sweep", now="2026-11-13T21:50:00Z"), "STALL") if "merge-turn" in l] == [
        "STALL|merge-turn|LAND-NONE|lane=a|pr=none|step=none|idle_m=20"]
    beat(world, now="2026-11-13T21:55:00Z")
    assert not [l for l in lines(world.run("sweep", now="2026-11-13T21:56:00Z"), "STALL") if "merge-turn" in l]
    beat(world, "--done", "1", now="2026-11-13T21:56:00Z")
    assert [l for l in lines(world.run("sweep", now="2026-11-13T22:16:00Z"), "STALL") if "merge-turn" in l] == [
        "STALL|merge-turn|LAND-DONE|lane=a|pr=20|step=4b|idle_m=20"]


def test_a_live_land_keeps_the_turn_past_the_grace(world):
    # #58: the turn names a PR that merged long ago, and the next PR's land is
    # live in a long wait. No take may free the turn under it.
    world.run("merge-turn", "take", "--lane", "a", "--prs", "20", env=A, now="2026-11-13T21:00:00Z")
    world.data["pr_state"] = {"20": "MERGED"}
    world.data["pr_closed"] = {"20": "2026-11-13T21:05:00Z"}
    beat(world, now="2026-11-13T21:59:00Z")
    assert "|free=no" in world.run("merge-turn", "show").stdout
    busy = world.run("merge-turn", "take", "--lane", "b", env=B)
    assert busy.returncode == 1 and busy.stdout.startswith("MERGE-TURN|busy|lane=a|"), busy.stdout
    # The run ends: the grace applies again.
    beat(world, "--done", "0")
    assert world.run("merge-turn", "take", "--lane", "b", env=B).stdout.strip() == "MERGE-TURN|taken|lane=b"


def test_a_release_under_a_live_land_is_refused_even_with_force(world):
    world.run("merge-turn", "take", "--lane", "a", "--prs", "20", env=A, now="2026-11-13T21:50:00Z")
    world.run("merge-turn", "take", "--lane", "b", env=B)
    beat(world, now="2026-11-13T21:59:00Z")
    for env, extra in ((A, ()), (B, ("--force",))):
        out = world.run("merge-turn", "release", "--lane", "a", *extra, env=env)
        assert out.returncode == 1, out.stdout
        assert out.stdout.strip() == "MERGE-TURN|land-live|lane=a|pr=20|step=4b|beat_m=1|retry when it ends"
    assert "|lane=a|" in world.run("merge-turn", "show").stdout.splitlines()[0]
    # A finished run releases as before.
    beat(world, "--done", "0")
    assert world.run("merge-turn", "release", "--lane", "a", env=A).stdout.strip() == (
        "MERGE-TURN|released|lane=a|to=b")


def test_a_release_with_to_is_refused_and_names_yield(world):
    world.run("merge-turn", "take", "--lane", "a", "--prs", "20", env=A)
    world.run("merge-turn", "take", "--lane", "b", env=B)
    world.run("merge-turn", "take", "--lane", "c", env=C)
    out = world.run("merge-turn", "release", "--lane", "a", "--to", "c", env=A)
    assert out.returncode == 2, out.stdout
    assert out.stdout.startswith("REFUSED|merge-turn release takes no --to") and "yield" in out.stdout
    assert "|lane=a|" in world.run("merge-turn", "show").stdout.splitlines()[0]


def test_a_hung_land_that_still_beats_frees_at_the_stale_limit(world):
    # #58 review: the stale limit stays the backstop. A healthy land renews the
    # turn at its start and before its merge, so only a hung run reaches it.
    world.run("merge-turn", "take", "--lane", "a", "--prs", "20", env=A, now="2026-11-13T19:59:00Z")
    world.run("merge-turn", "take", "--lane", "b", env=B, now="2026-11-13T21:00:00Z")
    beat(world, now="2026-11-13T21:59:00Z")
    assert "|stale=yes|free=yes" in world.run("merge-turn", "show").stdout
    out = world.run("merge-turn", "release", "--lane", "a", "--force", env=B)
    assert out.returncode == 0 and out.stdout.strip() == "MERGE-TURN|released|lane=a|to=b", out.stdout


def test_main_red_set_can_name_the_reds_issue_and_a_reset_adds_it(world):
    # #61: issue= tells pr-merge-land.sh which PR is the fix. It shows only when named.
    out = world.run("main-red", "set", "--issue", "61", "--note", "run 9", env=DIRECTOR, now="2026-11-13T20:00:00Z")
    assert out.stdout.strip() == "MAIN-RED|set|agent=dir-1[pr-director|m:e]@box|age_m=0|issue=61|note=run 9"
    world.run("main-red", "clear", env=DIRECTOR)
    world.run("main-red", "set", "--note", "run 10", env=DIRECTOR, now="2026-11-13T20:00:00Z")
    # The issue is filed after the mark: a re-set names it and keeps the first time and note.
    again = world.run("main-red", "set", "--issue", "62", env=DIRECTOR, now="2026-11-13T20:30:00Z")
    assert again.stdout.strip() == "MAIN-RED|set|agent=dir-1[pr-director|m:e]@box|age_m=30|issue=62|note=run 10"
    assert world.run("main-red", "show", now="2026-11-13T20:30:00Z").stdout.strip() == again.stdout.strip()
