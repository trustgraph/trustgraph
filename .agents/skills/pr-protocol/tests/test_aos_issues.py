"""`aos-issues.py` and `aos-claim-issue.py`: what is taken, and claiming it."""
from __future__ import annotations

import json
import os
import stat
import subprocess
import sys
from pathlib import Path

import pytest

SKILL = Path(__file__).resolve().parents[1]
SCRIPTS = SKILL / "scripts"
AGENT = "coord-1[pr-coordinator|opus:high]@box"
OLD = "impl-2[pr-implementer|sonnet:high]@box"

# The world file is the forge: the PR writes land in it, so a re-read sees them.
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
def flag(name):
    return args[args.index(name) + 1] if name in args else None
if args[:2] == ["repo", "view"]:
    print("acme/w"); sys.exit(0)
def rest_pages(rows):
    return [rows[i:i + 100] for i in range(0, len(rows), 100)] or [[]]
def pr_rows():
    world["pr_reads"] = world.get("pr_reads", 0) + 1
    save()
    late = world.get("late_prs", []) if world["pr_reads"] > 1 else []
    return world["prs"] + late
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
                   "headRefOid": r.get("headRefOid", "0" * 40), "headRefName": r.get("headRefName") or r.get("head") or "pr/x",
                   "baseRefName": r.get("baseRefName", "main"),
                   "labels": {"nodes": [{"name": lab["name"]} for lab in r["labels"]]}} for r in nodes]}}}})
if args[:2] == ["api", "graphql"] and "pullRequests(states: OPEN" in " ".join(args):
    gql_prs(pr_rows())
if args[:3] == ["api", "--paginate", "--slurp"]:
    if "/issues?" in args[3]:
        out(rest_pages([{"number": r["number"], "title": r["title"], "labels": r["labels"],
                         "created_at": r["createdAt"], "assignees": r.get("assignees", [])}
                        for r in world["issues"]]))
if args[:2] == ["issue", "view"]:
    out(next(i for i in world["issues"] + world.get("closed", []) if i["number"] == int(args[2])))
if args[:2] == ["label", "list"]:
    out([])
if args[:2] == ["pr", "list"]:
    rows = pr_rows()
    if "--head" in args:
        rows = [p for p in rows if p.get("head") == flag("--head")]
    out(rows)
if args[:2] == ["pr", "view"]:
    pr = next(p for p in world["prs"] if p["number"] == int(args[2]))
    out({"state": "OPEN", "body": pr["body"], "url": f"https://github.com/acme/w/pull/{pr['number']}"})
if args[:2] == ["pr", "create"]:
    if os.environ.get("FAKE_FAIL_CREATE"):
        sys.stderr.write("create refused"); sys.exit(1)
    n = world.get("next", 900)
    body = open(flag("--body-file")).read()
    world["prs"].append({"number": n, "title": flag("--title"), "isDraft": True, "labels": [], "body": body,
                         "createdAt": "2026-11-14T00:00:00Z", "head": flag("--head")})
    save()
    log({"create": n, "body": body, "base": flag("--base"), "head": flag("--head"), "draft": "--draft" in args,
         "labels": [args[i + 1] for i, a in enumerate(args) if a == "--label"]})
    print(f"https://github.com/acme/w/pull/{n}"); sys.exit(0)
if args[:2] == ["pr", "edit"]:
    pr = next(p for p in world["prs"] if p["number"] == int(args[2]))
    pr["body"] = open(flag("--body-file")).read() + os.environ.get("FAKE_EDIT_SUFFIX", "")
    save()
    log({"edit": pr["number"], "body": pr["body"]}); sys.exit(0)
if args[:2] == ["pr", "close"]:
    if os.environ.get("FAKE_FAIL_CLOSE"):
        sys.stderr.write("close refused"); sys.exit(1)
    world["prs"] = [p for p in world["prs"] if p["number"] != int(args[2])]
    save()
    log({"close": int(args[2])}); sys.exit(0)
if args[0] == "api" and "/labels/" in args[1]:
    name = args[1].rsplit("/", 1)[1].replace("%3A", ":")
    if name in world.get("labels", []):
        out({"name": name})
    sys.stderr.write("gh: Not Found (HTTP 404)"); sys.exit(1)
if args[0] == "api":
    n = re.search(r"issues/(\d+)/comments", args[1]).group(1)
    for c in world.get("comments", {}).get(n, []):
        print(json.dumps(c))
    sys.exit(0)
sys.stderr.write("fake gh: unhandled " + " ".join(args) + "\n"); sys.exit(1)
'''

FAKE_TAG = r'''#!/usr/bin/env bash
printf '%s\n' "$*" >> "$FAKE_TAGS"
[ -z "${FAKE_TAG_FAIL:-}" ] || { echo "post failed" >&2; exit 1; }
echo 7001
'''


def claim_tag(pr, agent):
    """Assembled, never pasted: a whole live tag in a source file is a live act."""
    return "<!-" + f"- @aos action=issue-claim skill=s agent={agent} pr={pr} -->"


def issue(n, *labels, title=None, assignees=()):
    return {"number": n, "title": title or f"issue {n}", "labels": [{"name": x} for x in labels],
            "assignees": [{"login": a} for a in assignees], "createdAt": "2026-11-01T00:00:00Z", "state": "OPEN"}


def pr(n, body, draft=True, labels=()):
    return {"number": n, "title": f"pr {n}", "isDraft": draft, "labels": [{"name": x} for x in labels],
            "body": body, "createdAt": "2026-11-13T00:00:00Z"}


def _exe(path: Path, text: str) -> None:
    path.write_text(text)
    path.chmod(path.stat().st_mode | stat.S_IEXEC)


class World:
    def __init__(self, tmp: Path):
        self.tmp = tmp
        self.bin = tmp / "bin"
        self.bin.mkdir()
        _exe(self.bin / "gh", FAKE_GH)
        _exe(tmp / "aos-tag.sh", FAKE_TAG)
        self.path = tmp / "world.json"
        self.log = tmp / "log.jsonl"
        self.tags = tmp / "tags.log"
        self.data = {"issues": [], "prs": [], "comments": {}}
        self.checkout = tmp / "co"
        origin = tmp / "origin.git"
        git = lambda *a, cwd=tmp: subprocess.run(["git", *a], cwd=cwd, check=True, capture_output=True)  # noqa: E731
        git("init", "-q", "--bare", "-b", "main", str(origin))
        git("init", "-q", "-b", "main", str(self.checkout))
        for k, v in (("user.name", "t"), ("user.email", "t@t")):
            git("config", k, v, cwd=self.checkout)
        (self.checkout / "f").write_text("x\n")
        git("add", "f", cwd=self.checkout)
        git("commit", "-q", "-m", "base", cwd=self.checkout)
        git("remote", "add", "origin", str(origin), cwd=self.checkout)
        git("push", "-q", "origin", "main", cwd=self.checkout)
        self.origin = origin

    def run(self, script, *args, env=None):
        self.path.write_text(json.dumps(self.data))
        e = os.environ.copy()
        e.update(PATH=f"{self.bin}:{e['PATH']}", FAKE_WORLD=str(self.path), FAKE_LOG=str(self.log),
                 FAKE_TAGS=str(self.tags), GH_REPO="acme/w", AOS_TAG_SH=str(self.tmp / "aos-tag.sh"),
                 AOS_AGENT=AGENT, AOS_SKILL="pr-coordinator", **(env or {}))
        proc = subprocess.run([str(SCRIPTS / script), *map(str, args)], env=e, capture_output=True, text=True,
                              cwd=self.checkout)
        self.data = json.loads(self.path.read_text())
        return proc

    def logged(self):
        return [json.loads(x) for x in self.log.read_text().splitlines()] if self.log.exists() else []

    def tag_calls(self):
        return self.tags.read_text().splitlines() if self.tags.exists() else []


@pytest.fixture
def world(tmp_path):
    return World(tmp_path)


def kinds(proc, kind):
    return [ln for ln in proc.stdout.splitlines() if ln.startswith(kind + "|")]


def test_unlinked_comes_only_from_a_pr_that_links_nothing(world):
    world.data["issues"] = [issue(10, "P2"), issue(11, "P2"), issue(12, "P2")]
    world.data["prs"] = [pr(500, "Closes #10\n\nLike #11, this one."), pr(501, "Batch for #12."),
                         pr(502, "Refs #4000 (closed).\n\nBatch for #11.")]
    proc = world.run("aos-issues.py")
    assert proc.returncode == 0, proc.stdout + proc.stderr
    assert kinds(proc, "UNLINKED") == ["UNLINKED|11|P2|pr=502|issue 11", "UNLINKED|12|P2|pr=501|issue 12"]


def test_active_lists_linked_issues_by_priority_with_the_claimant(world):
    world.data["issues"] = [issue(10, "P2"), issue(11, "P0"), issue(12), issue(13, "P1", assignees=["shared"])]
    world.data["prs"] = [pr(500, "Closes #10, #11", labels=["lane:a"]), pr(501, "Batch for #12.", draft=False)]
    world.data["comments"] = {"11": [{"id": 1, "created_at": "2026-11-13T00:00:00Z",
                                      "body": f"{claim_tag(500, AGENT)}\nClaimed.\n\n{AGENT}"}]}
    proc = world.run("aos-issues.py")
    assert proc.returncode == 0, proc.stdout + proc.stderr
    assert proc.stdout.splitlines() == [
        f"ACTIVE|11|P0|pr=500|draft|lane=a|by={AGENT}|issue 11",
        "ACTIVE|10|P2|pr=500|draft|lane=a|by=none|issue 10",
        "UNLINKED|12|none|pr=501|issue 12",
        "ASSIGNED|13|P1|shared|issue 13",
    ]


def test_free_is_candidates_then_the_untriaged(world):
    world.data["issues"] = [issue(10, "P2", "bug"), issue(11, "P2"), issue(12), issue(13, "trigger-gated"), issue(14)]
    world.data["prs"] = [pr(500, "Refs #11, #14")]
    proc = world.run("aos-issues.py", "--free")
    assert proc.returncode == 0, proc.stdout + proc.stderr
    assert proc.stdout.splitlines() == ["CANDIDATE|10|P2|bug|none|issue 10", "UNTRIAGED|12|issue 12"]


def test_claim_opens_a_draft_from_an_empty_commit_and_tags_each_issue(world):
    world.data["issues"] = [issue(10, "P2", title="fix the thing"), issue(11, "P2")]
    proc = world.run("aos-claim-issue.py", 10, 11, "--branch", "pr/thing")
    assert proc.returncode == 0, proc.stdout + proc.stderr
    assert kinds(proc, "CLAIMED") == ["CLAIMED|10|pr=900|tag=7001", "CLAIMED|11|pr=900|tag=7001"]
    assert kinds(proc, "LINK") == ["LINK|https://github.com/acme/w/pull/900"]
    [create] = world.logged()
    assert create["body"] == "Closes #10\nCloses #11\n" and create["draft"] and create["head"] == "pr/thing"
    assert create["base"] == "main"
    show = lambda *a: subprocess.run(["git", *a], cwd=world.origin, capture_output=True, text=True).stdout  # noqa: E731
    assert show("rev-parse", "pr/thing^{tree}") == show("rev-parse", "main^{tree}")
    assert "Closes" not in show("log", "-1", "--format=%B", "pr/thing")
    assert world.tag_calls()[0].startswith("10 issue-claim --pr 900 --body-file ")


def test_a_refs_draft_refers_to_each_issue(world):
    world.data["issues"] = [issue(10, "P2"), issue(11, "P2")]
    proc = world.run("aos-claim-issue.py", 10, 11, "--branch", "part-2", "--refs")
    assert proc.returncode == 0, proc.stdout + proc.stderr
    assert world.logged()[0]["body"] == "Refs #10\nRefs #11\n"


def test_a_draft_takes_the_lane_flag_as_its_label(world):
    world.data["issues"] = [issue(10, "P2", "lane:docs")]
    world.data["labels"] = ["lane:ux"]
    proc = world.run("aos-claim-issue.py", 10, "--branch", "pr/thing", "--lane", "ux")
    assert proc.returncode == 0, proc.stdout + proc.stderr
    assert world.logged()[0]["labels"] == ["lane:ux"]


def test_a_lane_flag_with_no_such_label_refuses_before_any_write(world):
    world.data["issues"] = [issue(10, "P2")]
    proc = world.run("aos-claim-issue.py", 10, "--branch", "pr/thing", "--lane", "nope")
    assert proc.returncode == 2
    assert kinds(proc, "INSTRUMENT") == [
        "INSTRUMENT|no label lane:nope in this repo; create it (gh label create lane:nope) or fix --lane"]
    assert world.logged() == [] and world.tag_calls() == []
    assert subprocess.run(["git", "rev-parse", "--verify", "-q", "pr/thing"], cwd=world.origin).returncode != 0


def test_a_bare_lane_label_names_no_lane(world):
    world.data["issues"] = [issue(10, "P2", "lane:"), issue(11, "P2", "lane:platform")]
    proc = world.run("aos-claim-issue.py", 10, 11, "--branch", "pr/thing")
    assert proc.returncode == 0, proc.stdout + proc.stderr
    assert world.logged()[0]["labels"] == ["lane:platform"]


def test_a_draft_takes_the_issues_one_lane_label(world):
    world.data["issues"] = [issue(10, "P2", "lane:platform"), issue(11, "P2", "lane:platform"), issue(12, "P2")]
    proc = world.run("aos-claim-issue.py", 10, 11, 12, "--branch", "pr/thing")
    assert proc.returncode == 0, proc.stdout + proc.stderr
    assert world.logged()[0]["labels"] == ["lane:platform"]


def test_issues_in_two_lanes_open_an_unlabeled_draft_and_say_so(world):
    world.data["issues"] = [issue(10, "P2", "lane:a"), issue(11, "P2", "lane:b")]
    proc = world.run("aos-claim-issue.py", 10, 11, "--branch", "pr/thing")
    assert proc.returncode == 0, proc.stdout + proc.stderr
    assert world.logged()[0]["labels"] == []
    assert "NOTE|no lane label: the issues name lanes a, b; add one with gh pr edit 900 --add-label lane:<x>" in (
        proc.stdout)


def test_no_lane_anywhere_opens_an_unlabeled_draft(world):
    world.data["issues"] = [issue(10, "P2")]
    proc = world.run("aos-claim-issue.py", 10, "--branch", "pr/thing")
    assert proc.returncode == 0, proc.stdout + proc.stderr
    assert world.logged()[0]["labels"] == [] and "lane" not in proc.stdout


def test_lane_goes_with_branch_only(world):
    world.data["issues"] = [issue(10, "P2")]
    world.data["prs"] = [pr(500, "Work.")]
    proc = world.run("aos-claim-issue.py", 10, "--pr", 500, "--lane", "ux")
    assert proc.returncode == 2 and "--lane goes with --branch" in proc.stderr
    assert world.logged() == []


def test_your_own_claim_does_not_stop_you(world):
    world.data["issues"] = [issue(10, "P2")]
    world.data["prs"] = [pr(500, "Closes #10")]
    world.data["comments"] = {"10": [{"id": 1, "created_at": "x", "body": f"{claim_tag(500, AGENT)}\nmine\n\n{AGENT}"}]}
    proc = world.run("aos-claim-issue.py", 10, "--branch", "part-2", "--refs")
    assert proc.returncode == 0, proc.stdout + proc.stderr
    assert "TAKEN" not in proc.stdout and "--for" not in world.tag_calls()[0]


def test_a_taken_issue_asks_for_confirmation_and_writes_nothing(world):
    world.data["issues"] = [issue(10, "P2")]
    world.data["prs"] = [pr(500, "Closes #10")]
    world.data["comments"] = {"10": [{"id": 1, "created_at": "x", "body": f"{claim_tag(500, OLD)}\nmine\n\n{OLD}"}]}
    proc = world.run("aos-claim-issue.py", 10, "--branch", "pr/two")
    assert proc.returncode == 3
    assert proc.stdout.splitlines() == [f"TAKEN|10|pr=500|by={OLD}"]
    assert world.logged() == [] and world.tag_calls() == []
    assert subprocess.run(["git", "rev-parse", "--verify", "-q", "pr/two"], cwd=world.origin).returncode != 0


def test_takeover_claims_it_and_names_the_old_holder(world):
    world.data["issues"] = [issue(10, "P2")]
    world.data["prs"] = [pr(500, "Closes #10")]
    world.data["comments"] = {"10": [{"id": 1, "created_at": "x", "body": f"{claim_tag(500, OLD)}\nmine\n\n{OLD}"}]}
    proc = world.run("aos-claim-issue.py", 10, "--branch", "pr/two", "--takeover")
    assert proc.returncode == 0, proc.stdout + proc.stderr
    assert f"--for {OLD}" in world.tag_calls()[0]
    assert f"NOTE|tell {OLD} on #500 that #10 moved to #900" in proc.stdout


def test_an_older_pr_that_links_it_meanwhile_wins_and_the_new_draft_closes(world):
    world.data["issues"] = [issue(10, "P2")]
    world.data["late_prs"] = [pr(899, "Closes #10")]
    proc = world.run("aos-claim-issue.py", 10, "--branch", "pr/race")
    assert proc.returncode == 3
    assert kinds(proc, "COLLISION") == ["COLLISION|10|pr=899"]
    assert {"close": 900} in world.logged()
    assert world.tag_calls() == []


def test_a_lost_race_whose_draft_will_not_close_says_to_close_it(world):
    world.data["issues"] = [issue(10, "P2")]
    world.data["late_prs"] = [pr(899, "Closes #10")]
    proc = world.run("aos-claim-issue.py", 10, "--branch", "pr/race", env={"FAKE_FAIL_CLOSE": "1"})
    assert proc.returncode == 1
    assert "NOTE|this claim lost the race; close the draft #900 by hand, then stop" in proc.stdout


def test_linking_an_open_pr_appends_refs_and_keeps_its_body(world):
    world.data["issues"] = [issue(10, "P2"), issue(11, "P2")]
    world.data["prs"] = [pr(4811, "Placeholder draft for the batch.\n\nRefs #11")]
    proc = world.run("aos-claim-issue.py", 10, 11, "--pr", 4811)
    assert proc.returncode == 0, proc.stdout + proc.stderr
    [edit] = world.logged()
    assert edit["body"] == "Placeholder draft for the batch.\n\nRefs #11\n\nRefs #10\n"
    assert len(world.tag_calls()) == 2


def test_closes_on_an_open_pr_adds_closes_where_only_refs_stood(world):
    world.data["issues"] = [issue(10, "P2")]
    world.data["prs"] = [pr(500, "Work.\n\nRefs #10")]
    proc = world.run("aos-claim-issue.py", 10, "--pr", 500, "--closes")
    assert proc.returncode == 0, proc.stdout + proc.stderr
    assert world.logged()[0]["body"] == "Work.\n\nRefs #10\n\nCloses #10\n"


def test_a_pr_link_that_collides_is_taken_back_out(world):
    world.data["issues"] = [issue(10, "P2")]
    world.data["prs"] = [pr(500, "Work.")]
    world.data["late_prs"] = [pr(900, "Closes #10")]
    proc = world.run("aos-claim-issue.py", 10, "--pr", 500)
    assert proc.returncode == 3
    assert kinds(proc, "COLLISION") == ["COLLISION|10|pr=900"]
    assert world.logged()[-1]["body"] == "Work.\n"
    assert world.tag_calls() == []


def test_a_back_out_over_another_seats_edit_says_so_and_touches_nothing(world):
    world.data["issues"] = [issue(10, "P2")]
    world.data["prs"] = [pr(500, "Work.")]
    world.data["late_prs"] = [pr(900, "Closes #10")]
    proc = world.run("aos-claim-issue.py", 10, "--pr", 500, env={"FAKE_EDIT_SUFFIX": "\nanother seat's line"})
    assert proc.returncode == 1
    assert len(world.logged()) == 1
    assert "take out by hand" in proc.stdout
    assert "NOTE|this claim lost the race; take its lines out of #500 by hand, then stop" in proc.stdout
    assert "re-run" not in proc.stdout


def test_a_failed_create_says_the_branch_stands(world):
    world.data["issues"] = [issue(10, "P2")]
    proc = world.run("aos-claim-issue.py", 10, "--branch", "pr/x", env={"FAKE_FAIL_CREATE": "1"})
    assert proc.returncode == 1
    assert "the branch pr/x stands with no PR" in proc.stdout


def test_a_rerun_after_a_failed_create_reuses_the_branch(world):
    world.data["issues"] = [issue(10, "P2")]
    first = world.run("aos-claim-issue.py", 10, "--branch", "pr/x", env={"FAKE_FAIL_CREATE": "1"})
    assert "re-run the same command" in first.stdout and "--pr" not in first.stdout
    proc = world.run("aos-claim-issue.py", 10, "--branch", "pr/x")
    assert proc.returncode == 0, proc.stdout + proc.stderr
    assert "NOTE|reusing pr/x" in proc.stdout
    assert kinds(proc, "CLAIMED") == ["CLAIMED|10|pr=900|tag=7001"]


def stack_lower(world):
    """A lower PR's branch with work on it, then main moves on: the #1696 shape."""
    git = lambda *a: subprocess.run(["git", *a], cwd=world.checkout, check=True, capture_output=True)  # noqa: E731
    (world.checkout / "low").write_text("lower work\n")
    git("add", "low")
    git("commit", "-q", "-m", "lower work")
    git("push", "-q", "origin", "HEAD:refs/heads/pr/lower")
    git("reset", "-q", "--hard", "HEAD~1")
    (world.checkout / "m").write_text("main moved\n")
    git("add", "m")
    git("commit", "-q", "-m", "main moved")
    git("push", "-q", "origin", "HEAD:refs/heads/main")


def test_base_cuts_the_draft_on_the_lower_branch_and_opens_it_there(world):
    world.data["issues"] = [issue(10, "P2")]
    stack_lower(world)
    proc = world.run("aos-claim-issue.py", 10, "--branch", "pr/upper", "--base", "pr/lower")
    assert proc.returncode == 0, proc.stdout + proc.stderr
    [create] = world.logged()
    assert create["base"] == "pr/lower" and create["head"] == "pr/upper"
    show = lambda *a: subprocess.run(["git", *a], cwd=world.origin, capture_output=True, text=True).stdout  # noqa: E731
    assert show("rev-parse", "pr/upper^{tree}") == show("rev-parse", "pr/lower^{tree}")
    assert show("rev-parse", "pr/upper^") == show("rev-parse", "pr/lower")
    assert show("diff", "--name-only", "pr/lower", "pr/upper") == ""


def test_base_reuses_a_branch_cut_on_the_same_base_and_refuses_it_on_main(world):
    world.data["issues"] = [issue(10, "P2")]
    stack_lower(world)
    first = world.run("aos-claim-issue.py", 10, "--branch", "pr/upper", "--base", "pr/lower",
                      env={"FAKE_FAIL_CREATE": "1"})  # fmt: skip
    assert first.returncode == 1, first.stdout + first.stderr
    on_main = world.run("aos-claim-issue.py", 10, "--branch", "pr/upper")
    assert on_main.returncode == 2 and "pick another --branch" in on_main.stdout
    proc = world.run("aos-claim-issue.py", 10, "--branch", "pr/upper", "--base", "pr/lower")
    assert proc.returncode == 0, proc.stdout + proc.stderr
    assert "NOTE|reusing pr/upper" in proc.stdout
    assert [e["base"] for e in world.logged()] == ["pr/lower"]


def test_base_goes_with_branch_only(world):
    world.data["issues"] = [issue(10, "P2")]
    world.data["prs"] = [pr(500, "Closes #11")]
    proc = world.run("aos-claim-issue.py", 10, "--pr", 500, "--base", "pr/lower")
    assert proc.returncode == 2 and "--base goes with --branch" in proc.stderr
    assert world.logged() == []


def test_a_branch_with_work_on_it_is_not_reused(world):
    world.data["issues"] = [issue(10, "P2")]
    git = lambda *a: subprocess.run(["git", *a], cwd=world.checkout, check=True, capture_output=True)  # noqa: E731
    (world.checkout / "g").write_text("work\n")
    git("add", "g")
    git("commit", "-q", "-m", "work")
    git("push", "-q", "origin", "HEAD:refs/heads/pr/x")
    proc = world.run("aos-claim-issue.py", 10, "--branch", "pr/x")
    assert proc.returncode == 2
    assert "pick another --branch" in proc.stdout
    assert world.logged() == []


def test_an_empty_tip_over_work_is_not_reused(world):
    world.data["issues"] = [issue(10, "P2")]
    git = lambda *a: subprocess.run(["git", *a], cwd=world.checkout, check=True, capture_output=True)  # noqa: E731
    (world.checkout / "g").write_text("work\n")
    git("add", "g")
    git("commit", "-q", "-m", "work")
    git("commit", "-q", "--allow-empty", "-m", "retrigger")
    git("push", "-q", "origin", "HEAD:refs/heads/pr/x")
    proc = world.run("aos-claim-issue.py", 10, "--branch", "pr/x")
    assert proc.returncode == 2
    assert "pick another --branch" in proc.stdout
    assert world.logged() == []


def test_a_branch_with_an_open_pr_points_to_pr(world):
    world.data["issues"] = [issue(10, "P2")]
    world.run("aos-claim-issue.py", 10, "--branch", "pr/x", env={"FAKE_TAG_FAIL": "1"})
    proc = world.run("aos-claim-issue.py", 10, "--branch", "pr/x")
    assert proc.returncode == 2
    assert "#900 is open on pr/x. If it is your draft, re-run with --pr 900; otherwise pick another --branch" in proc.stdout


def test_a_failed_tag_says_how_to_finish(world):
    world.data["issues"] = [issue(10, "P2")]
    proc = world.run("aos-claim-issue.py", 10, "--branch", "pr/x", env={"FAKE_TAG_FAIL": "1"})
    assert proc.returncode == 1
    assert kinds(proc, "LINK") == ["LINK|https://github.com/acme/w/pull/900"]
    assert "NOTE|#900 stands; re-run with --pr 900 to finish the claim" in proc.stdout


def test_a_closed_issue_is_not_claimed(world):
    world.data["closed"] = [dict(issue(10), state="CLOSED")]
    proc = world.run("aos-claim-issue.py", 10, "--branch", "pr/x")
    assert proc.returncode == 2
    assert world.logged() == []
