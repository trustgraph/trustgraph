"""`aos-project.py`: the status snapshot, and the view-only project board (setup, sync), with `derive_state`."""
from __future__ import annotations

import json
import os
import shutil
import stat
import subprocess
import sys
from pathlib import Path

import pytest

SKILL = Path(__file__).resolve().parents[1]
SCRIPTS = SKILL / "scripts"
SCRIPT = SCRIPTS / "aos-project.py"
FIXTURE = Path(__file__).with_name("fixture.aos-pr-skills.env")
NOW = "2026-11-16T12:00:00Z"
REPO = "acme/w"



def _load_core():
    """board_core, loaded on its own against the fixture config, whatever copy another test file imported first."""
    import importlib.util

    old = os.environ.get("AOS_PR_SKILLS_ENV")
    os.environ["AOS_PR_SKILLS_ENV"] = str(FIXTURE)
    try:
        spec = importlib.util.spec_from_file_location("board_core_fixture", SCRIPTS / "board_core.py")
        mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(mod)
    finally:
        if old is None:
            os.environ.pop("AOS_PR_SKILLS_ENV")
        else:
            os.environ["AOS_PR_SKILLS_ENV"] = old
    return mod


board_core = _load_core()

# The world file is the forge and the board. Every GraphQL call is logged by
# its operation name, so a test counts the calls and reads the writes.
FAKE_GH = f"#!{sys.executable}\n" + r'''import json, os, re, sys
args = sys.argv[1:]
path = os.environ["FAKE_WORLD"]
world = json.load(open(path))
def save():
    json.dump(world, open(path, "w"))
def log(entry):
    with open(os.environ["FAKE_LOG"], "a") as f:
        f.write(json.dumps(entry) + "\n")
def out(obj):
    sys.stdout.write(json.dumps(obj)); sys.exit(0)
STR = r'"(?:[^"\\]|\\.)*"'
if os.environ.get("FAKE_GH_FAIL"):
    sys.stderr.write("HTTP 502"); sys.exit(1)
if args[:2] == ["issue", "view"]:
    out(world["closed"][args[2]])
if args[:2] == ["label", "list"]:
    if not world.get("labels"):
        sys.exit(0)  # gh prints nothing, not [], when no label matches
    out([{"name": n} for n in world.get("labels", [])])
if args[:2] != ["api", "graphql"]:
    sys.stderr.write("fake gh: unhandled " + " ".join(args) + "\n"); sys.exit(1)
req = json.loads(sys.stdin.read())
q, var = req["query"], req.get("variables", {})
op = re.search(r"(?:query|mutation) (\w+)", q).group(1)
log({"op": op, "query": q, "variables": var})
forge, proj = world["forge"], world.get("project")
def conn(nodes):
    return {"nodes": nodes}
def issue_page(after):
    start = int(after or 0)
    page = forge["issues"][start:start + 100]
    more = start + 100 < len(forge["issues"])
    return {"totalCount": len(forge["issues"]), "pageInfo": {"hasNextPage": more, "endCursor": str(start + 100)},
            "nodes": page}
def pr_page(after):
    start = int(after or 0)
    more = start + 100 < len(forge["prs"])
    return {"pageInfo": {"hasNextPage": more, "endCursor": str(start + 100)},
            "nodes": forge["prs"][start:start + 100]}
if op == "AosForge":
    out({"data": {"repository": {
        "issues": issue_page(None),
        "pullRequests": pr_page(None),
        "merged": conn(forge.get("merged", [])),
        "milestones": conn(forge.get("milestones", [])),
        "board": conn(forge.get("board", [])),
    }}})
if op == "AosPrs":
    if os.environ.get("FAKE_FAIL_PR_PAGE"):
        sys.stderr.write("HTTP 502"); sys.exit(1)
    out({"data": {"repository": {"pullRequests": pr_page(var.get("after"))}}})
if op == "AosIssues":
    out({"data": {"repository": {"issues": issue_page(var.get("after"))}}})
def field(fid):
    return next(f for f in proj["fields"] if f["id"] == fid)
def by_name(name):
    return next((f for f in proj["fields"] if f["name"] == name), None)
def value(it, name):
    f = by_name(name)
    v = it["values"].get(f["id"]) if f else None
    if v is None:
        return None
    if f["dataType"] == "TEXT":
        return {"text": v}
    o = next((o for o in f["options"] if o["id"] == v), None)
    return {"name": o["name"], "optionId": v} if o else None
if op == "AosBoard":
    if proj is None:
        out({"data": {"repositoryOwner": {}}})
    items = [{"id": it["id"], "isArchived": it.get("isArchived", False), "content": it["content"],
              "status": value(it, "Status"), "priority": value(it, "Priority"), "lane": value(it, "Lane"),
              "seat": value(it, "Seat")} for it in proj["items"]]
    out({"data": {"repositoryOwner": {"projectV2": {
        "id": proj["id"], "title": proj["title"], "viewerCanUpdate": proj.get("canUpdate", True),
        "fields": conn([{k: v for k, v in f.items()} for f in proj["fields"]]),
        "items": {"pageInfo": {"hasNextPage": False, "endCursor": None}, "nodes": items}}}}})
def options(text):
    found = []
    for m in re.finditer(r"\{(?:id: (" + STR + r"), )?name: (" + STR + r"), color: (\w+), description: (" + STR + r")\}", text):
        found.append({"id": json.loads(m.group(1)) if m.group(1) else None, "name": json.loads(m.group(2)),
                      "color": m.group(3), "description": json.loads(m.group(4))})
    return found
def new_id():
    world["seq"] = world.get("seq", 0) + 1
    return f"N{world['seq']}"
if op == "AosOptions":
    fid = json.loads(re.search(r"fieldId: (" + STR + ")", q).group(1))
    f = field(fid)
    drop = os.environ.get("FAKE_DROP_IDS")
    opts = []
    for o in options(q):
        if not o["id"] or drop:
            o["id"] = new_id()
        opts.append(o)
    f["options"] = opts
    kept = {o["id"] for o in opts}
    for it in proj["items"]:  # GitHub clears an item value whose option is gone
        if it["values"].get(fid) not in (None, *kept):
            it["values"].pop(fid)
    save()
    out({"data": {"updateProjectV2Field": {"projectV2Field": {"id": fid, "options": opts}}}})
if op == "AosField":
    name = json.loads(re.search(r"name: (" + STR + r")[,}]", q).group(1))
    kind = re.search(r"dataType: (\w+)", q).group(1)
    f = {"id": new_id(), "name": name, "dataType": kind}
    if kind == "SINGLE_SELECT":
        f["options"] = [{**o, "id": new_id()} for o in options(q)]
    proj["fields"].append(f)
    save()
    out({"data": {"createProjectV2Field": {"projectV2Field": f}}})
if op == "AosSync":
    answers = {}
    for m in re.finditer(r"(w\d+): (\w+)\(input: \{(.*?)\}\) \{", q):
        alias, verb, body = m.groups()
        get = lambda k: json.loads(re.search(k + r": (" + STR + ")", body).group(1))
        if verb == "addProjectV2ItemById":
            cid = get("contentId")
            n = next(i["number"] for i in forge["issues"] if i["id"] == cid)
            item = {"id": new_id(), "content": {"__typename": "Issue", "number": n, "state": "OPEN",
                                                "repository": {"nameWithOwner": world["repo"]}}, "values": {}}
            proj["items"].append(item)
            answers[alias] = {"item": {"id": item["id"]}}
            continue
        it = next(i for i in proj["items"] if i["id"] == get("itemId"))
        fid = get("fieldId")
        if verb == "clearProjectV2ItemFieldValue":
            it["values"].pop(fid, None)
        elif "singleSelectOptionId" in body:
            it["values"][fid] = get("singleSelectOptionId")
        else:
            it["values"][fid] = get("text")
        answers[alias] = {"clientMutationId": None}
    save()
    out({"data": answers})
sys.stderr.write("fake gh: unhandled op " + op + "\n"); sys.exit(1)
'''


def tag(action, agent, **fields):
    """Assembled, never pasted: a whole live tag in a source file is a live act."""
    extra = "".join(f" {k}={v}" for k, v in fields.items())
    return "<!-" + f"- @aos action={action} skill=s agent={agent}{extra} -->"


def comment(cid, action, agent="impl-1[pr-implementer|m:e]@box", text="", at="2026-11-16T10:00:00Z", **fields):
    return {"databaseId": cid, "createdAt": at, "body": f"{tag(action, agent, **fields)}\n{text}\n\n{agent}"}


def gissue(n, *labels, title=None, milestone=None, blocked=()):
    return {"id": f"I_{n}", "number": n, "title": title or f"issue {n}", "createdAt": "2026-11-01T00:00:00Z",
            "labels": {"nodes": [{"name": x} for x in labels]},
            "milestone": {"title": milestone} if milestone else None,
            "blockedBy": {"nodes": [{"number": b, "state": s} for b, s in blocked]}}


def gpr(n, body, draft=True, labels=(), comments=(), head="h1", title=None, created="2026-11-16T09:00:00Z"):
    return {"number": n, "title": title or f"pr {n}", "isDraft": draft, "createdAt": created, "body": body,
            "headRefOid": head, "labels": {"nodes": [{"name": x} for x in labels]},
            "comments": {"nodes": list(comments)}}


def opt(oid, name, color="GRAY"):
    return {"id": oid, "name": name, "color": color, "description": ""}


def template_project():
    """A fresh GitHub template project, as the board started."""
    return {
        "id": "PVT_1", "title": "work in flight", "canUpdate": True,
        "fields": [
            {"id": "F_title", "name": "Title", "dataType": "TITLE"},
            {"id": "F_status", "name": "Status", "dataType": "SINGLE_SELECT",
             "options": [opt("s_back", "Backlog"), opt("s_ready", "Ready"), opt("s_prog", "In progress"),
                         opt("s_rev", "In review"), opt("s_done", "Done")]},
            {"id": "F_pri", "name": "Priority", "dataType": "SINGLE_SELECT",
             "options": [opt("p0", "P0"), opt("p1", "P1"), opt("p2", "P2")]},
            {"id": "F_size", "name": "Size", "dataType": "SINGLE_SELECT", "options": [opt("z1", "S")]},
            {"id": "F_ms", "name": "Milestone", "dataType": "MILESTONE"},
        ],
        "items": [],
    }


def item(iid, n, state="OPEN", repo=REPO, **values):
    return {"id": iid, "content": {"__typename": "Issue", "number": n, "state": state,
                                   "repository": {"nameWithOwner": repo}}, "values": values}


class World:
    def __init__(self, tmp: Path):
        self.tmp = tmp
        self.bin = tmp / "bin"
        self.bin.mkdir()
        gh = self.bin / "gh"
        gh.write_text(FAKE_GH)
        gh.chmod(gh.stat().st_mode | stat.S_IEXEC)
        self.path = tmp / "world.json"
        self.log = tmp / "log.jsonl"
        self.home = tmp / "aos"
        self.data = {"repo": REPO, "forge": {"issues": [], "prs": [], "merged": [], "milestones": [], "board": []},
                     "project": None, "closed": {}, "labels": []}
        self.config = None

    def board(self, project="acme/2", priorities="P0 P1 P2"):
        text = FIXTURE.read_text().replace('AOS_PRIORITIES="P0 P1 P2"', f'AOS_PRIORITIES="{priorities}"')
        self.config = self.tmp / "board.aos-pr-skills.env"
        self.config.write_text(text + f'AOS_PROJECT="{project}"\n')

    def run(self, *args, now=NOW, env=None, keep=False):
        if not keep or not self.path.exists():
            self.path.write_text(json.dumps(self.data))
        e = os.environ.copy()
        e.update(PATH=f"{self.bin}:{e['PATH']}", FAKE_WORLD=str(self.path), FAKE_LOG=str(self.log),
                 AOS_BOARD_HOME=str(self.home), AOS_BOARD_NOW=now, GH_REPO=REPO, TZ="UTC", AOS_SYNC_PAUSE_S="0")
        if self.config:
            e["AOS_PR_SKILLS_ENV"] = str(self.config)
        e.update(env or {})
        return subprocess.run([sys.executable, str(SCRIPT), *args], env=e, capture_output=True, text=True,
                              cwd=self.tmp)

    def state(self) -> dict:
        return json.loads(self.path.read_text())

    def calls(self, op=None) -> list[dict]:
        if not self.log.exists():
            return []
        rows = [json.loads(ln) for ln in self.log.read_text().splitlines()]
        return [r for r in rows if op is None or r["op"] == op]

    def values(self, n) -> dict:
        """Item `n`'s board values by field name."""
        proj = self.state()["project"]
        it = next(i for i in proj["items"] if i["content"]["number"] == n)
        out = {}
        for f in proj["fields"]:
            v = it["values"].get(f["id"])
            if v is None:
                continue
            out[f["name"]] = v if f["dataType"] == "TEXT" else next(o["name"] for o in f["options"] if o["id"] == v)
        return out


@pytest.fixture
def world(tmp_path):
    return World(tmp_path)


def lines(proc, kind):
    return [ln for ln in proc.stdout.splitlines() if ln.startswith(kind + "|")]


def busy_forge(w: World):
    """One issue in each state, a PR in review with a claim, one with a hold."""
    impl, rev = "impl-1[pr-implementer|m:e]@box", "rev-1[pr-review-owner|m:e]@box"
    w.data["forge"]["issues"] = [
        gissue(1, "P1", "lane:a", title="in progress", milestone="v1"),
        gissue(2, "P0", "lane:b", title="in review", milestone="v1"),
        gissue(3, "P2", "ready", "lane:a", title="queued a"),
        gissue(4, "P1", "ready", "lane:a", title="queued a first"),
        gissue(5, "P2", "held", title="held one"),
        gissue(6, title="untriaged"),
        gissue(7, "P2", title="backlog", milestone="v1", blocked=[(6, "OPEN"), (9, "CLOSED")]),
        gissue(8, "active-board", title="Active board"),
    ]
    w.data["forge"]["prs"] = [
        gpr(21, "Closes #2", draft=False, labels=("lane:b",), head="h2",
            comments=[comment(301, "review-claim", rev), comment(302, "finding", rev, head="h2")]),
        gpr(20, "Closes #1", labels=("lane:a",), comments=[comment(201, "hold", impl)]),
    ]
    w.data["forge"]["merged"] = [
        {"number": 19, "title": "landed today", "mergedAt": "2026-11-16T09:00:00Z", "body": "Closes #11"},
        {"number": 18, "title": "landed long ago", "mergedAt": "2026-11-14T09:00:00Z", "body": ""},
    ]
    w.data["forge"]["milestones"] = [
        {"title": "v2", "dueOn": None, "open": {"totalCount": 9}, "closed": {"totalCount": 0}},
        {"title": "v1", "dueOn": "2026-12-01T00:00:00Z", "open": {"totalCount": 3}, "closed": {"totalCount": 1}},
    ]
    w.data["forge"]["board"] = [{"number": 8, "comments": {"nodes": [
        comment(101, "register", "coord-a[pr-coordinator|m:e]@box", text="t3: thread=T-a", lane="a")]}}]


# ── derive_state and pr_review ───────────────────────────────────────────────


def state(*labels, pr=None, closed=False, threads=None):
    return board_core.derive_state({"number": 1, "state": "CLOSED" if closed else "OPEN", "names": set(labels)},
                                   pr, threads)


def a_pr(draft=True, lane="none", acts=()):
    return {"number": 9, "isDraft": draft, "lane": lane, "acts": list(acts), "headRefOid": "h"}


def test_derive_state_maps_each_rule_in_order():
    assert state("P1", closed=True, pr=a_pr())["status"] == "Done"
    assert state("held", "P1", "ready", pr=a_pr(draft=False))["status"] == "Needs you"
    assert state("design-wanted")["status"] == "Needs you"
    assert state("owner-action")["status"] == "Needs you"  # AOS_PARKED in the fixture
    assert state("P1", "ready", pr=a_pr(draft=False))["status"] == "In review"
    assert state("P1", "ready", pr=a_pr())["status"] == "In progress"
    assert state("P1", "ready")["status"] == "Ready"
    assert state("P2")["status"] == "Backlog"
    assert state("bug")["status"] == "Inbox"
    assert state("active-board", "P1")["status"] is None


def test_derive_state_yields_priority_lane_area_and_seat():
    act = {"id": 1, "at": "2026-11-16T10:00:00Z", "action": "hold", "fields": {}, "agent": "impl-9", "lines": []}
    s = state("P2", "lane:x", "area:auth", "bug", "ready", pr=a_pr(lane="y", acts=[act]), threads={"y": "T-y"})
    assert (s["priority"], s["lane"], s["area"], s["seat"], s["thread"]) == ("P2", "y", "area:auth", "impl-9", "T-y")
    s = state("P0", "lane:x", threads={"x": "T-x"})
    assert (s["lane"], s["seat"], s["thread"], s["pr"]) == ("x", "none", "T-x", None)


def _acts(*specs):
    out = []
    for k, (action, agent, fields) in enumerate(specs):
        out.append({"id": 100 + k, "at": "2026-11-16T10:00:00Z", "action": action, "fields": fields,
                    "agent": agent, "lines": []})
    return out


def test_pr_review_follows_the_claim_hold_and_finding_rules():
    r = board_core.pr_review(_acts(("review-claim", "rev", {}), ("finding", "rev", {"head": "h"})), "h")
    assert (r["review"], r["claims"], r["findings"]) == ("findings=1", ["rev"], [101])
    r = board_core.pr_review(_acts(("finding", "rev", {}), ("finding-ack", "impl", {"ids": "100"})), "h")
    assert r["findings"] == [] and r["review"] == "unclaimed" and r["seat"] == "impl"
    # A release from a seat that never claimed clears every claim; with for=, only the one it names.
    r = board_core.pr_review(_acts(("review-claim", "a", {}), ("review-claim", "b", {}),
                                   ("review-release", "coord", {"for": "a"})), "h")
    assert r["claims"] == ["b"]
    r = board_core.pr_review(_acts(("review-claim", "a", {}), ("review-release", "coord", {})), "h")
    assert r["claims"] == []
    r = board_core.pr_review(_acts(("hold", "impl", {}), ("hold-clear", "impl", {})), "h")
    assert r["holds"] == []
    r = board_core.pr_review(_acts(("hold", "impl", {})), "h")
    assert r["review"] == "hold"


def test_a_signoff_stands_only_on_this_head_with_nothing_after_it():
    assert board_core.pr_review(_acts(("signoff", "rev", {"head": "h"})), "h")["review"] == "signed-off"
    assert board_core.pr_review(_acts(("signoff", "rev", {"head": "h"}), ("review-release", "rev", {})),
                                "h")["review"] == "signed-off"
    assert not board_core.pr_review(_acts(("signoff", "rev", {"head": "old"})), "h")["signed_off"]
    assert not board_core.pr_review(_acts(("signoff", "rev", {"head": "h"}), ("reopen", "x", {})), "h")["signed_off"]


def test_board_core_reads_aos_project_and_defaults_to_no_board(tmp_path):
    config = tmp_path / "c.env"
    config.write_text(FIXTURE.read_text() + 'AOS_PROJECT="acme/7"\n')
    code = "import board_core as b; print(repr(b.PROJECT))"
    for path, want in ((config, "'acme/7'"), (FIXTURE, "''")):
        proc = subprocess.run([sys.executable, "-B", "-c", code], cwd=SCRIPTS, capture_output=True, text=True,
                              env={**os.environ, "AOS_PR_SKILLS_ENV": str(path)})
        assert proc.stdout.strip() == want, proc.stderr


# ── status ───────────────────────────────────────────────────────────────────


def test_status_prints_the_fixed_snapshot_with_no_board(world):
    busy_forge(world)
    proc = world.run("status")
    assert proc.returncode == 0, proc.stdout + proc.stderr
    kinds = [ln.split("|", 1)[0] for ln in proc.stdout.splitlines()]
    order = ["STATUS", "RELEASE", "COUNT", "FLIGHT", "NEEDS", "QUEUE", "BLOCKED", "MERGED", "INBOX"]
    assert [k for k in order if k in kinds] == order
    assert [k for k in kinds if k in order] == sorted((k for k in kinds if k in order), key=order.index)
    assert lines(proc, "STATUS")[0].startswith(f"STATUS|repo={REPO}|at={NOW}|age_s=0|board=none|issues=8|prs=2")
    assert lines(proc, "RELEASE") == ["RELEASE|v1|due=2026-12-01|done=1/4"]
    assert lines(proc, "COUNT") == ["COUNT|Inbox=1|Backlog=1|Ready=2|In progress=1|In review=1|Needs you=1"]
    assert lines(proc, "FLIGHT") == [
        "FLIGHT|1|P1|pr=20|draft|lane=a|seat=impl-1[pr-implementer|m:e]@box|thread=T-a|In progress|review=hold"
        "|age=3h|in progress",
        "FLIGHT|2|P0|pr=21|ready|lane=b|seat=rev-1[pr-review-owner|m:e]@box|thread=none|In review"
        "|review=findings=1|age=3h|in review",
    ]
    assert lines(proc, "NEEDS") == ["NEEDS|5|P2|held|held one"]
    assert lines(proc, "QUEUE") == ["QUEUE|a|2|#4,#3"]
    assert lines(proc, "BLOCKED") == [
        "BLOCKED|7|by=#6|backlog",
        "BLOCKED|pr=20|by=hold:impl-1[pr-implementer|m:e]@box|pr 20",
        "BLOCKED|pr=21|by=findings:302|pr 21",
    ]
    assert lines(proc, "MERGED") == ["MERGED|19|issues=#11|ago=3h|landed today"]
    assert lines(proc, "INBOX") == ["INBOX|6|untriaged"]
    assert "Active board" not in proc.stdout


def test_status_answers_from_the_cache_until_it_is_old(world):
    busy_forge(world)
    assert world.run("status").returncode == 0
    assert world.run("status", now="2026-11-16T12:01:00Z").returncode == 0
    assert len(world.calls("AosForge")) == 1
    proc = world.run("status", now="2026-11-16T12:01:00Z")
    assert lines(proc, "STATUS")[0].split("|")[3] == "age_s=60"
    world.run("status", "--fresh", now="2026-11-16T12:01:00Z")
    world.run("status", now="2026-11-16T12:10:00Z")
    assert len(world.calls("AosForge")) == 3


def test_status_filters_by_issue_lane_and_release(world):
    busy_forge(world)
    world.data["closed"]["30"] = {"number": 30, "state": "CLOSED", "title": "old", "labels": [{"name": "P2"}],
                                  "milestone": None}
    proc = world.run("status", "--issue", "2")
    assert lines(proc, "ISSUE") == [
        "ISSUE|2|In review|P0|lane=b|area=none|milestone=v1|pr=21|review=findings=1"
        "|seat=rev-1[pr-review-owner|m:e]@box|thread=none|blocked_by=none|in review"]
    assert lines(world.run("status", "--issue", "30"), "ISSUE")[0].startswith("ISSUE|30|Done|P2|")
    proc = world.run("status", "--lane", "a")
    assert [ln.split("|")[1] for ln in lines(proc, "FLIGHT")] == ["1"]
    assert lines(proc, "QUEUE") == ["QUEUE|a|2|#4,#3"] and not lines(proc, "MERGED")
    proc = world.run("status", "--release")
    assert lines(proc, "RELEASE") == ["RELEASE|v1|due=2026-12-01|done=1/4"]
    assert [ln.split("|")[1:3] for ln in lines(proc, "ITEM")] == [["2", "In review"], ["1", "In progress"],
                                                                  ["7", "Backlog"]]
    assert lines(world.run("status", "--release", "v2"), "RELEASE") == ["RELEASE|v2|due=none|done=0/9"]
    assert lines(world.run("status", "--release", "v9"), "RELEASE") == ["RELEASE|v9|not an open milestone"]
    data = json.loads(world.run("status", "--json").stdout)
    assert {i["number"]: i["status"] for i in data["issues"]}[3] == "Ready" and data["release"]["title"] == "v1"


def test_status_pages_past_100_issues(world):
    world.data["forge"]["issues"] = [gissue(n, "P2") for n in range(1, 151)]
    proc = world.run("status")
    assert "issues=150" in lines(proc, "STATUS")[0]
    assert [c["variables"].get("after") for c in world.calls("AosIssues")] == ["100"]


def test_status_reads_every_issue_past_the_old_window(world):
    world.data["forge"]["issues"] = [gissue(n, "P2") for n in range(1, 351)]
    proc = world.run("status")
    assert proc.returncode == 0, proc.stdout
    assert "issues=350" in lines(proc, "STATUS")[0]


def test_status_reads_every_open_pr_past_one_page(world):
    world.data["forge"]["prs"] = [gpr(n, "no refs") for n in range(1, 251)]
    proc = world.run("status")
    assert proc.returncode == 0, proc.stdout
    assert "prs=250" in lines(proc, "STATUS")[0]
    assert [c["variables"].get("after") for c in world.calls("AosPrs")] == ["100", "200"]


def test_status_with_100_prs_asks_for_no_second_page(world):
    world.data["forge"]["prs"] = [gpr(n, "no refs") for n in range(1, 101)]
    proc = world.run("status")
    assert "prs=100" in lines(proc, "STATUS")[0]
    assert world.calls("AosPrs") == []


def test_a_failed_pr_page_is_instrument(world):
    world.data["forge"]["prs"] = [gpr(n, "no refs") for n in range(1, 151)]
    proc = world.run("status", env={"FAKE_FAIL_PR_PAGE": "1"})
    assert proc.returncode == 2 and lines(proc, "INSTRUMENT"), proc.stdout


def test_a_failed_read_is_instrument(world):
    proc = world.run("status", env={"FAKE_GH_FAIL": "1"})
    assert proc.returncode == 2 and lines(proc, "INSTRUMENT"), proc.stdout


def test_status_runs_from_a_bare_repo_with_only_the_skills(world, tmp_path):
    """install.md: the skills, a .aos-pr-skills.env with no AOS_PROJECT, no other file of this repo."""
    bare = tmp_path / "bare"
    skills = bare / ".agents" / "skills"
    skills.mkdir(parents=True)
    for d in SKILL.parent.glob("pr-*"):
        shutil.copytree(d, skills / d.name, ignore=shutil.ignore_patterns("__pycache__", ".pytest_cache"))
    subprocess.run(["git", "init", "-q"], cwd=bare, check=True)
    (bare / ".aos-pr-skills.env").write_text('AOS_PRIORITIES="P1 P2"\nAOS_KINDS="bug"\nAOS_PARKED=""\n'
                                         'AOS_UNSCHEDULED=""\nAOS_NOT_AREA=""\n')
    busy_forge(world)
    world.path.write_text(json.dumps(world.data))
    env = {k: v for k, v in os.environ.items() if k != "AOS_PR_SKILLS_ENV"}
    env.update(PATH=f"{world.bin}:{env['PATH']}", FAKE_WORLD=str(world.path), FAKE_LOG=str(world.log),
               AOS_BOARD_NOW=NOW, GH_REPO=REPO, TZ="UTC")
    script = skills / "pr-protocol" / "scripts" / "aos-project.py"
    proc = subprocess.run([sys.executable, str(script), "status"], cwd=bare, env=env, capture_output=True, text=True)
    assert proc.returncode == 0, proc.stdout + proc.stderr
    assert "board=none" in lines(proc, "STATUS")[0] and lines(proc, "FLIGHT")
    assert (bare / ".aos" / "status.json").is_file()


# ── setup ────────────────────────────────────────────────────────────────────


def test_setup_refuses_with_no_board_named(world):
    proc = world.run("setup")
    assert proc.returncode == 1 and lines(proc, "SETUP")[0].startswith("SETUP|refused|AOS_PROJECT is empty")
    assert world.calls() == []


def test_setup_adds_what_is_missing_and_keeps_option_ids_and_values(world):
    world.board(priorities="P0 P1 P2 P3")
    world.data["labels"] = ["lane:files", "lane:brain", "ready"]
    proj = world.data["project"] = template_project()
    proj["fields"][1]["options"].insert(2, opt("s_owner", "Blocked"))  # an option the owner added
    proj["items"] = [item("IT1", 1, F_status="s_rev", F_pri="p1")]
    proc = world.run("setup")
    assert proc.returncode == 0, proc.stdout + proc.stderr
    assert lines(proc, "ADD") == ["ADD|Status|Inbox,Needs you", "ADD|Priority|P3"]
    assert lines(proc, "CREATE") == ["CREATE|Lane|single_select|brain,files", "CREATE|Seat|text"]
    assert lines(proc, "KEEP") == ["KEEP|Status|Blocked"] and not lines(proc, "WARN")
    assert lines(proc, "VIEW") and lines(proc, "WORKFLOW")
    assert lines(proc, "SETUP")[-1] == "SETUP|done|changes=4|next=aos-project.py sync"
    status = next(f for f in world.state()["project"]["fields"] if f["name"] == "Status")
    assert [o["name"] for o in status["options"]] == ["Inbox", "Backlog", "Ready", "Blocked", "In progress",
                                                       "In review", "Needs you", "Done"]
    assert {o["name"]: o["id"] for o in status["options"]}["In review"] == "s_rev"
    assert world.values(1) == {"Status": "In review", "Priority": "P1"}


def test_setup_twice_changes_nothing(world):
    world.board()
    world.data["project"] = template_project()
    assert world.run("setup").returncode == 0
    writes = len([c for c in world.calls() if c["op"] in ("AosOptions", "AosField")])
    proc = world.run("setup", keep=True)
    assert lines(proc, "SETUP")[-1].startswith("SETUP|done|changes=0")
    assert len([c for c in world.calls() if c["op"] in ("AosOptions", "AosField")]) == writes
    assert {ln.split("|")[1] for ln in lines(proc, "OK")} == {"Status", "Priority", "Lane", "Seat"}


def test_setup_never_rewrites_a_field_of_another_type(world):
    world.board()
    proj = world.data["project"] = template_project()
    proj["fields"].append({"id": "F_lane", "name": "Lane", "dataType": "TEXT"})
    proc = world.run("setup")
    assert lines(proc, "CONFLICT")[0].startswith("CONFLICT|Lane|is TEXT, wants SINGLE_SELECT")
    assert next(f for f in world.state()["project"]["fields"] if f["name"] == "Lane")["dataType"] == "TEXT"


def test_setup_says_so_when_option_ids_change_and_sync_restores_the_items(world):
    world.board()
    busy_forge(world)
    proj = world.data["project"] = template_project()
    proj["items"] = [item("IT2", 2, F_status="s_rev")]
    proc = world.run("setup", env={"FAKE_DROP_IDS": "1"})
    assert lines(proc, "WARN")[0].startswith("WARN|Status|option ids changed for Backlog,Ready,In progress")
    assert "Status" not in world.values(2)
    world.run("sync", keep=True)
    assert world.values(2)["Status"] == "In review"


def test_setup_refuses_a_board_it_cannot_change(world):
    world.board()
    world.data["project"] = {**template_project(), "canUpdate": False}
    proc = world.run("setup")
    assert proc.returncode == 1 and "cannot change the project" in proc.stdout


# ── sync ─────────────────────────────────────────────────────────────────────


def test_sync_does_nothing_with_no_board(world):
    proc = world.run("sync")
    assert proc.returncode == 0 and lines(proc, "SYNC") == ["SYNC|off|AOS_PROJECT is empty"]
    assert world.calls() == []


def test_sync_needs_setup_first_and_writes_nothing(world):
    world.board()
    busy_forge(world)
    world.data["project"] = template_project()
    proc = world.run("sync")
    assert proc.returncode == 2 and "run aos-project.py setup" in lines(proc, "INSTRUMENT")[0]
    assert not world.calls("AosSync")


def _set_up(world):
    world.board()
    busy_forge(world)
    world.data["labels"] = ["lane:a"]
    world.data["project"] = template_project()
    assert world.run("setup").returncode == 0
    world.data = world.state()


def test_sync_writes_the_state_then_only_the_changes(world):
    _set_up(world)
    proj = world.data["project"]
    proj["items"] = [item("IT1", 1, F_status="s_back"), item("IT8", 8, F_status="s_back"),
                     item("IT9", 9, state="CLOSED", F_status="s_rev"),
                     item("ITX", 1, repo="other/repo", F_status="s_back"),
                     {**item("ITA", 3, F_status="s_back"), "isArchived": True}]
    seat_field = next(f for f in proj["fields"] if f["name"] == "Seat")
    proj["items"][2]["values"][seat_field["id"]] = "someone"
    proc = world.run("sync", keep=False)
    assert proc.returncode == 0, proc.stdout + proc.stderr
    assert world.values(1) == {"Status": "In progress", "Priority": "P1", "Lane": "a",
                               "Seat": "impl-1[pr-implementer|m:e]@box t3:T-a"}
    assert world.values(2) == {"Status": "In review", "Priority": "P0", "Lane": "b",
                               "Seat": "rev-1[pr-review-owner|m:e]@box"}
    assert world.values(5) == {"Status": "Needs you", "Priority": "P2"}
    assert world.values(6) == {"Status": "Inbox"}
    assert world.values(8) == {}  # the active board's own issue is not work
    assert world.values(9) == {"Status": "Done"}
    other = next(i for i in world.state()["project"]["items"] if i["id"] == "ITX")
    assert other["values"] == {"F_status": "s_back"}
    archived = next(i for i in world.state()["project"]["items"] if i["id"] == "ITA")
    assert list(archived["values"].values()) == ["s_back"]
    summary = lines(proc, "SYNC")[0]
    assert summary.startswith("SYNC|project=acme/2|items=") and "|added=5|" in summary and "|lane_options=1" in summary
    assert "WRITE|1|Status|Backlog->In progress" in proc.stdout
    lane = next(f for f in world.state()["project"]["fields"] if f["name"] == "Lane")
    assert [o["name"] for o in lane["options"]] == ["a", "b"] and lane["options"][0]["id"].startswith("N")

    before = len(world.calls("AosSync"))
    proc = world.run("sync", keep=True)
    assert "|writes=0|" in lines(proc, "SYNC")[0] and len(world.calls("AosSync")) == before

    st = world.state()
    st["forge"]["issues"][3]["labels"]["nodes"].append({"name": "P0"})  # #4 is now P0 too (the highest wins)
    world.path.write_text(json.dumps(st))
    proc = world.run("sync", keep=True)
    assert lines(proc, "WRITE") == ["WRITE|4|Priority|P1->P0"]
    assert "|writes=1|" in lines(proc, "SYNC")[0]


def test_sync_maps_each_added_item_past_one_batch(world):
    """More adds than one request holds: each answer maps back to its own issue."""
    world.board()
    world.data["labels"] = ["lane:a"]
    world.data["project"] = template_project()
    assert world.run("setup").returncode == 0
    world.data = world.state()
    world.data["forge"]["issues"] = [gissue(n, "P0" if n % 2 else "P2") for n in range(1, 26)]
    proc = world.run("sync")
    assert "|added=25|" in lines(proc, "SYNC")[0], proc.stdout + proc.stderr
    assert {n: world.values(n).get("Priority") for n in range(1, 26)} == {
        n: "P0" if n % 2 else "P2" for n in range(1, 26)}


def test_sync_writes_the_cache_status_reads(world):
    _set_up(world)
    world.run("sync")
    world.run("status", keep=True)
    assert len(world.calls("AosForge")) == 1


def test_status_and_the_board_agree_after_sync(world):
    _set_up(world)
    world.run("sync")
    data = json.loads(world.run("status", "--json", keep=True).stdout)
    on_board = {i["content"]["number"] for i in world.state()["project"]["items"]}
    for row in data["issues"]:
        if row["status"] is None:
            assert row["number"] not in on_board
        else:
            assert world.values(row["number"]).get("Status") == row["status"], row


def test_sync_refuses_a_missing_priority_before_any_write(world):
    _set_up(world)
    world.data["forge"]["issues"].append(gissue(40, "P9"))
    st = dict(world.data)
    cfg = world.config.read_text().replace('AOS_PRIORITIES="P0 P1 P2"', 'AOS_PRIORITIES="P0 P1 P2 P9"')
    world.config.write_text(cfg)
    proc = world.run("sync")
    assert proc.returncode == 2 and "Priority lacks P9" in lines(proc, "INSTRUMENT")[0], proc.stdout
    assert not world.calls("AosSync") and not world.calls("AosOptions")[1:]
    assert st["project"]["items"] == world.state()["project"]["items"]


def test_closed_items_and_issueless_prs_go_through_derive_state(world):
    _set_up(world)
    closed_board = item("ITB", 50, state="CLOSED", F_status="s_back")
    closed_board["content"]["labels"] = {"nodes": [{"name": "active-board"}]}
    world.data["project"]["items"] = [closed_board]
    world.data["forge"]["prs"].append(gpr(22, "docs only", draft=False, labels=("P1",)))
    world.run("sync")
    assert world.values(50) == {}  # a closed board is still not work: no Done
    flight = [ln for ln in lines(world.run("status", "--fresh"), "FLIGHT") if "pr=22" in ln]
    assert flight == ["FLIGHT|none|P1|pr=22|ready|lane=none|seat=none|thread=none|In review|review=unclaimed"
                      "|age=3h|pr 22"]
