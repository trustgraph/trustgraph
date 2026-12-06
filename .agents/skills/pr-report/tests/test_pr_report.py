"""pr-report.py: the window, the numbers it collects, the store, and replace."""

from __future__ import annotations

import importlib.util
import json
import os
import re
import subprocess
import sys
from datetime import datetime, timezone
from pathlib import Path

import pytest

SKILL = Path(__file__).resolve().parents[1]
SCRIPT = SKILL / "scripts" / "pr-report.py"
NOW = "2026-12-05T12:00:00Z"
M = 1_000_000

# The forge: GraphQL answers from the world file, two rows a page, so the update-time stop is tested.
FAKE_GH = f"#!{sys.executable}\n" + r'''import json, os, re, sys
args = sys.argv[1:]
if os.environ.get("FAKE_GH_FAIL"):
    sys.stderr.write("HTTP 502\n"); sys.exit(1)
world = json.load(open(os.environ["FAKE_WORLD"]))
def out(obj):
    sys.stdout.write(json.dumps(obj)); sys.exit(0)
if args[:2] == ["repo", "view"]:
    out({"nameWithOwner": "acme/w", "url": "https://github.com/acme/w"})
fs = dict(args[i + 1].split("=", 1) for i, a in enumerate(args) if a == "-f")
q = fs["query"]
def page(rows):
    rows = sorted(rows, key=lambda r: r["updatedAt"], reverse=True)
    start = int(fs.get("after") or 0)
    part = rows[start:start + 2]
    return {"pageInfo": {"hasNextPage": start + 2 < len(rows), "endCursor": str(start + 2)}, "nodes": part}
if "pullRequests(first:" in q:
    with open(os.environ["FAKE_LOG"], "a") as f:
        f.write("prs " + (fs.get("after") or "0") + "\n")
    rows = [{k: v for k, v in p.items() if k != "comments"} for p in world["prs"]]
    out({"data": {"repository": {"pullRequests": page(rows)}}})
if "issues(first:100" in q:
    out({"data": {"repository": {"issues": page(world["issues"])}}})
if "open:issues(states:OPEN)" in q:
    out({"data": {"repository": {"open": {"totalCount": world["open"]},
                                 "parked": {"totalCount": len(world["parked"]), "nodes": world["parked"]}}}})
if "pullRequest(number:" in q:
    res = {}
    for alias, n in re.findall(r"(p\d+):pullRequest\(number:(\d+)\)", q):
        pr = next(p for p in world["prs"] if p["number"] == int(n))
        res[alias] = {"comments": {"nodes": [{"body": b} for b in pr.get("comments", [])]}}
    out({"data": {"repository": res}})
sys.stderr.write("unknown call: " + " ".join(args)); sys.exit(1)
'''


def pr(n, created, head, merged=None, closed=None, closes=(), comments=(), title=None, updated=None):
    last = max(x for x in (created, merged, closed) if x)
    return {"number": n, "title": title or f"PR {n}", "url": f"https://github.com/acme/w/pull/{n}",
            "state": "MERGED" if merged else "CLOSED" if closed else "OPEN", "isDraft": False,
            "createdAt": created, "updatedAt": updated or last, "mergedAt": merged, "closedAt": merged or closed,
            "headRefName": head, "closingIssuesReferences": {"nodes": [{"number": i} for i in closes]},
            "comments": list(comments)}  # fmt: skip


def issue(n, created, closed=None):
    return {"number": n, "title": f"I {n}", "state": "CLOSED" if closed else "OPEN", "createdAt": created,
            "updatedAt": closed or created, "closedAt": closed}  # fmt: skip


ROUND = "<!-- @aos action=round-start skill=pr-review-owner -->"
WORLD = {
    "prs": [
        pr(10, "2026-12-01T10:00:00Z", "pr/feat-a-3", merged="2026-12-01T14:00:00Z", closes=[33],
           comments=[ROUND, "a verdict", ROUND]),  # fmt: skip
        pr(11, "2026-12-02T09:00:00Z", "t3/x", closed="2026-12-03T09:00:00Z", title="Fix </script><b>x</b>"),
        pr(12, "2026-12-04T08:00:00Z", "pr/b", closes=[333]),
        pr(9, "2026-11-25T08:00:00Z", "pr/old", merged="2026-11-26T08:00:00Z", closes=[6]),
        pr(8, "2026-11-01T08:00:00Z", "pr/older", merged="2026-11-02T08:00:00Z"),  # before the stop
        pr(7, "2026-10-01T08:00:00Z", "pr/oldest", merged="2026-10-02T08:00:00Z"),
        pr(6, "2026-09-01T08:00:00Z", "pr/oldest2", merged="2026-09-02T08:00:00Z"),  # a page never read
    ],
    "issues": [
        issue(33, "2026-11-30T10:00:00Z", "2026-12-01T14:00:00Z"),
        issue(4, "2026-12-02T10:00:00Z"),
        issue(6, "2026-11-20T10:00:00Z", "2026-11-27T10:00:00Z"),
    ],
    "open": 5,
    "parked": [{"number": 2, "title": "an owner step", "createdAt": "2026-11-01T00:00:00Z"}],
}


def _msg(ts, mid, scale, branch="HEAD", cwd="/x/t3-abc", skill=None):
    usage = {"input_tokens": 1 * scale, "output_tokens": scale // 2, "cache_read_input_tokens": 8 * scale + scale // 2,
             "cache_creation_input_tokens": 0}  # fmt: skip
    content = [{"type": "text", "text": "hi"}]
    if skill:
        content.append({"type": "tool_use", "id": f"t-{mid}", "name": "Skill", "input": {"skill": skill}})
    return {"type": "assistant", "timestamp": ts, "gitBranch": branch, "cwd": cwd,
            "message": {"id": mid, "model": "claude-opus-5-5", "usage": usage, "content": content}}  # fmt: skip


def _write(path: Path, entries: list[dict]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("".join(json.dumps(e, separators=(",", ":")) + "\n" for e in entries))


def _transcripts(projects: Path, repo: Path) -> None:
    d = projects / re.sub(r"[/.]", "-", str(repo.resolve()))
    m1 = _msg("2026-12-01T11:00:00Z", "m1", M, branch="pr/feat-a-3", skill="pr-implementer")
    _write(d / "s1.jsonl", [
        _msg("2026-11-01T11:00:00Z", "m-old", M),  # before both windows
        _msg("2026-11-25T11:00:00Z", "m0", 4 * M // 10, branch="pr/feat-a-3"),  # the window before: 4 M
        m1, m1,  # one message id written twice: counted once (10 M)
        _msg("2026-12-02T10:00:00Z", "m2", M),  # HEAD: the session's last branch, PR 10 (10 M)
    ])  # fmt: skip
    # A title number links it (PR 12); the title names the role.
    _write(d / "s2.jsonl", [{"type": "custom-title", "customTitle": "rev #12"},
                            _msg("2026-12-04T10:00:00Z", "r1", 2 * M)])  # fmt: skip
    # An issue number in the branch links the PR that closes it.
    _write(d / "s3.jsonl", [_msg("2026-12-01T12:00:00Z", "c1", M // 2, branch="issue-33-fix", skill="pr-coordinator")])
    sub = d / "s1" / "subagents" / "agent-1.jsonl"
    _write(sub, [_msg("2026-12-03T10:00:00Z", "a1", 3 * M // 10, branch="main")])  # not linked
    sub.with_suffix(".meta.json").write_text(json.dumps({"agentType": "general-purpose", "description": "review round 1"}))


@pytest.fixture
def env(tmp_path: Path):
    repo = tmp_path / "repo"
    repo.mkdir()
    subprocess.run(["git", "init", "-q", str(repo)], check=True)
    cfg = tmp_path / "aos-pr-skills.env"
    cfg.write_text('AOS_REPORTS_DIR=".aos/reports"\nAOS_PARKED="operator"\n')
    bin_dir = tmp_path / "bin"
    bin_dir.mkdir()
    (bin_dir / "gh").write_text(FAKE_GH)
    (bin_dir / "gh").chmod(0o755)
    world = tmp_path / "world.json"
    world.write_text(json.dumps(WORLD))
    projects = tmp_path / "projects"
    _transcripts(projects, repo)
    log = tmp_path / "gh.log"
    e = {k: v for k, v in os.environ.items() if not k.startswith(("AOS_", "FAKE_"))}
    e |= {"AOS_PR_SKILLS_ENV": str(cfg), "CLAUDE_PROJECTS_DIR": str(projects), "FAKE_WORLD": str(world),
          "FAKE_LOG": str(log), "PATH": f"{bin_dir}:{e['PATH']}", "TZ": "UTC"}  # fmt: skip

    def run(*args: str, now: str = NOW, **extra: str) -> subprocess.CompletedProcess:
        return subprocess.run([sys.executable, str(SCRIPT), *args, "--now", now, "--jobs", "1"] if args[0] == "generate"
                              else [sys.executable, str(SCRIPT), *args, "--now", now],
                              cwd=repo, env={**e, **extra}, capture_output=True, text=True, timeout=120)  # fmt: skip

    run.repo, run.log, run.projects = repo, log, projects
    run.store = repo / ".aos" / "reports" / "pr-reports"
    return run


def _lines(out: str, tag: str) -> list[str]:
    return [ln for ln in out.splitlines() if ln.startswith(tag + "|")]


def test_generate_counts_the_window_and_the_one_before(env):
    r = env("generate", "--since", "7d", "--machine", "box-1", "--command-linking", "off")
    assert r.returncode == 0, r.stderr
    html = Path(_lines(r.stdout, "REPORT")[0].split("|", 1)[1])
    assert html == env.store / "2026-12-05T1200.html"
    nums = dict(kv.split("=", 1) for kv in _lines(r.stdout, "NUMBERS")[0].split("|", 1)[1].split())
    assert {k: nums[k] for k in ("prs_opened", "prs_merged", "prs_closed_unmerged",
           "issues_filed", "issues_closed", "issues_open", "median_merge_h")} == {
        "prs_opened": "3", "prs_merged": "1", "prs_closed_unmerged": "1", "issues_filed": "2",
        "issues_closed": "1", "issues_open": "5", "median_merge_h": "4.0"}  # fmt: skip

    d = json.loads(html.with_suffix(".json").read_text())
    assert (d["machine"], d["repoUrl"], nums["machine"]) == ("box-1", "https://github.com/acme/w", "box-1")
    # The 7 full days before today (Dec 5): Nov 28 to Dec 5, midnight to midnight, by day.
    assert (d["since"], d["until"], d["unit"]) == ("2026-11-28T00:00:00+00:00", "2026-12-05T00:00:00+00:00", "day")
    assert [b["short"] for b in d["buckets"]][::3] == ["Nov 28", "Dec 1", "Dec 4"] and len(d["buckets"]) == 7
    assert (d["rangeLabel"], d["rangeText"]) == ("7 days", "Nov 28 – Dec 4, 2026")
    assert not any(b["partial"] for b in d["buckets"]) and not d["tokPartial"] and not d["priorTokPartial"]
    by = {p["n"]: p for p in d["prs"]}
    assert set(by) == {10, 11, 12}  # #9 merged before the window; #8 is past the update stop
    assert by[10]["rounds"] == 2 and by[10]["ttm"] == 4.0 and by[10]["issues"] == 1 and by[10]["end"] == 3
    assert by[11]["state"] == "closed" and by[12]["state"] == "open"
    # Tokens in millions. Column 3 (Dec 1): the implementer 10 and the coordinator 5, both linked to #10.
    assert by[10]["tok"] == [0, 0, 0, 15, 10, 0, 0] and by[12]["tok"] == [0, 0, 0, 0, 0, 0, 20]
    roles = dict(zip(d["roles"], zip(*d["tok"])))
    assert roles["Implementer"] == (0, 0, 0, 10, 10, 0, 0)
    assert roles["Reviewer"] == (0, 0, 0, 0, 0, 3, 20)  # the subagent by its description, s2 by its title
    assert roles["Coordinator"] == (0, 0, 0, 5, 0, 0, 0)
    assert d["linkedShare"] == round(45 / 48, 3)
    assert d["openEnd"] == [4, 4, 5, 4, 5, 5, 5] and d["openStart"] == 4
    # Opus 5.5 list price: 1 M in x $4, 0.5 M out x $20, 8.5 M read x $0.2 = $15.70 per 10 M.
    assert d["cost"][3] == pytest.approx(15.7 * 1.5)
    assert d["prior"]["merged"] == 1 and d["prior"]["ttm"] == 24.0
    assert d["prior"]["tok"] == 4.0 and d["prior"]["issClosed"] == 1
    assert d["parked"] == [[2, "an owner step", 34]]
    assert env.log.read_text().split() == ["prs", "0", "prs", "2", "prs", "4"]  # it stopped at #8

    page = html.read_text()
    assert "__DATA__" not in page and "</script><b>" not in page and "<\\/script><b>x<\\/b>" in page
    assert (env.store / "index.html").read_text() == page
    assert "2026-12-05T1200" in (env.store / "manifest.js").read_text()
    assert (env.repo / ".aos" / ".gitignore").read_text() == "*\n"


def test_plan_defaults_since_the_last_report_or_to_7d(env):
    r = env("plan")
    assert r.returncode == 0 and _lines(r.stdout, "DEFAULT") == ["DEFAULT|7d|no report yet: the 7 days before today"]
    assert r.stdout.startswith("REPORTS|0|")
    assert env("generate", "--since", "7d").returncode == 0
    same_day = env("plan", now="2026-12-05T18:00:00Z").stdout
    assert _lines(same_day, "DEFAULT")[0].startswith("DEFAULT|7d|the newest report already reaches today")
    assert _lines(same_day, "REPLACE") == ["REPLACE|2026-12-05T1200|it has the same window: the 7 days before today"]
    later = env("plan", now="2026-12-07T12:00:00Z").stdout
    assert _lines(later, "LAST")[0].startswith("LAST|2026-12-05T1200|") and later.count("DEFAULT|last|") == 1
    assert _lines(env("plan", now="2026-12-20T12:00:00Z").stdout, "DEFAULT")[0].startswith("DEFAULT|7d|")
    r = env("generate", "--since", "last", now="2026-12-07T12:00:00Z")
    d = json.loads(Path(_lines(r.stdout, "REPORT")[0].split("|", 1)[1]).with_suffix(".json").read_text())
    assert (d["since"], d["until"]) == ("2026-12-05T00:00:00+00:00", "2026-12-07T00:00:00+00:00")
    assert d["unit"] == "hour" and len(d["buckets"]) == 48  # 48 hours: by hour


def test_a_mid_week_report_is_offered_for_replace_and_replaced(env):
    assert env("generate", "--since", "3d", now="2026-12-03T12:00:00Z").returncode == 0
    plan = env("plan").stdout
    assert _lines(plan, "REPLACE")[0].startswith("REPLACE|2026-12-03T1200|its window")
    assert env("generate", "--replace", "2026-11-01T0000").returncode == 1
    r = env("generate", "--since", "7d", "--replace", "2026-12-03T1200")
    assert r.returncode == 0 and _lines(r.stdout, "REPLACED") == ["REPLACED|2026-12-03T1200"]
    assert sorted(p.name for p in env.store.iterdir()) == [
        "2026-12-05T1200.html", "2026-12-05T1200.json", "index.html", "manifest.js"]  # fmt: skip
    assert "2026-12-03T1200" not in (env.store / "manifest.js").read_text()
    assert [ln.split("|")[1] for ln in _lines(env("plan").stdout, "REPLACE")] == ["2026-12-05T1200"]


def _json(r) -> dict:
    assert r.returncode == 0, r.stderr
    return json.loads(Path(_lines(r.stdout, "REPORT")[0].split("|", 1)[1]).with_suffix(".json").read_text())


def test_hours_include_today_and_weeks(env):
    d = _json(env("generate", "--since", "24h", "--command-linking", "off"))
    assert (d["since"], d["until"], d["unit"], d["rangeLabel"]) == (
        "2026-12-04T12:00:00+00:00", "2026-12-05T12:00:00+00:00", "hour", "24 hours")  # fmt: skip
    assert [d["buckets"][i]["short"] for i in (0, 1, 12)] == ["Dec 4", "13:00", "Dec 5"] and len(d["buckets"]) == 24
    assert d["prior"]["tok"] == 20.0  # s2 at Dec 4 10:00: in the 24 hours before
    d = _json(env("generate", "--since", "7d", "--include-today", now="2026-12-05T12:30:00Z"))
    assert (d["since"], d["until"]) == ("2026-11-29T00:00:00+00:00", "2026-12-05T12:30:00+00:00")
    assert [b["partial"] for b in d["buckets"]] == [False] * 6 + [True]
    assert d["buckets"][-1]["long"] == "Sat Dec 5 (00:00–12:30) (partial)"
    d = _json(env("generate", "--since", "60d"))
    starts = [datetime.fromisoformat(b["start"]) for b in d["buckets"]]
    assert d["unit"] == "week" and all(t.weekday() == 0 for t in starts[1:]) and d["buckets"][0]["partial"]


def test_tokens_before_the_transcript_limit_are_marked(env):
    (env.projects.parent / "settings.json").write_text(json.dumps({"cleanupPeriodDays": 10}))
    d = _json(env("generate", "--since", "7d"))
    assert (d["keepDays"], d["tokensFrom"]) == (10, "2026-11-25T12:00:00+00:00")
    assert not d["tokPartial"] and d["priorTokPartial"]  # the 7 days before start on Nov 21
    assert _json(env("generate", "--since", "14d"))["tokPartial"]


def test_a_failed_read_is_exit_2_and_writes_nothing(env):
    r = env("generate", FAKE_GH_FAIL="1")
    assert r.returncode == 2 and "HTTP 502" in r.stderr
    assert not list(env.store.glob("*.html"))


def test_window_specs():
    spec = importlib.util.spec_from_file_location("pr_report", SCRIPT)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    now = datetime(2026, 12, 5, 12, 40, tzinfo=timezone.utc)
    day = lambda d, h=0: datetime(2026, 12, d, h, tzinfo=timezone.utc)  # noqa: E731
    assert mod.window("1d", None, now, None) == (day(4), day(5))  # yesterday
    assert mod.window("7d", None, now, None) == (datetime(2026, 11, 28, tzinfo=timezone.utc), day(5))
    assert mod.window("7d", None, now, None, include_today=True) == (datetime(2026, 11, 29, tzinfo=timezone.utc), now)
    assert mod.window("6h", None, now, None) == (day(5, 6), day(5, 12))  # whole hours before the current one
    assert mod.window("2026-12-01", "2026-12-03", now, None) == (day(1), day(4))  # to the end of that day
    assert mod.window("2026-12-01", None, now, None) == (day(1), day(5))
    assert mod.window("last", None, now, None) == mod.window("7d", None, now, None)
    assert mod.window("last", None, now, day(5)) == mod.window("7d", None, now, None)  # it already reaches today
    assert mod.window("last", None, now, day(2, 9)) == (day(2, 9), day(5))
    assert [mod.unit_of(*mod.window(s, None, now, None)) for s in ("24h", "3d", "4d", "45d", "46d")] == [
        "hour", "hour", "day", "day", "week"]  # fmt: skip
    for bad in ("soon", "0d", "0h"):
        with pytest.raises(mod.Refuse):
            mod.window(bad, None, now, None)


def _bash(ts, mid, cmd, skill=None):
    """An assistant line with no usage: one Bash call (and a Skill load)."""
    content = [{"type": "tool_use", "id": f"b-{mid}", "name": "Bash", "input": {"command": cmd}}]
    if skill:
        content.append({"type": "tool_use", "id": f"s-{mid}", "name": "Skill", "input": {"skill": skill}})
    return {"type": "assistant", "timestamp": ts, "gitBranch": "main", "cwd": "/x/repo",
            "message": {"id": mid, "model": "claude-opus-5-5", "usage": {}, "content": content}}  # fmt: skip


def test_command_linking_follows_titles_commands_and_parents(env):
    d = env.projects / re.sub(r"[/.]", "-", str(env.repo.resolve()))
    # A merger on main: the PR it names first before any call, then the PR it named last.
    _write(d / "s4.jsonl", [
        _bash("2026-12-04T07:00:00Z", "k0", "echo start", skill="pr-merger"),
        _msg("2026-12-04T08:00:00Z", "k1", M, branch="main", cwd="/x/repo"),
        _bash("2026-12-04T09:00:00Z", "k2", "../pr-protocol/scripts/pr-merge-land.sh --gate 12"),
        _msg("2026-12-04T09:05:00Z", "k3", M, branch="main", cwd="/x/repo"),
        _bash("2026-12-04T10:00:00Z", "k4", "gh pr view 11 --json state"),
        _msg("2026-12-04T10:05:00Z", "k5", M, branch="main", cwd="/x/repo"),
    ])  # fmt: skip
    # A number in the title, not `#N`: issue 333, which PR 12 closes.
    _write(d / "s5.jsonl", [{"type": "custom-title", "customTitle": "rev-333 review owner"},
                            _msg("2026-12-03T10:00:00Z", "t1", M, branch="main", cwd="/x/repo")])  # fmt: skip
    # A coordinator names a PR, and stays fleet overhead.
    _write(d / "s6.jsonl", [_bash("2026-12-04T11:00:00Z", "q0", "gh pr view 12", skill="pr-coordinator"),
                            _msg("2026-12-04T11:05:00Z", "q1", M, branch="main", cwd="/x/repo")])  # fmt: skip

    def run(mode):
        r = env("generate", "--since", "7d", "--command-linking", mode)
        assert r.returncode == 0, r.stderr
        assert re.search(rf"^TIME\|total=[\d.]+s gh=[\d.]+s rounds=[\d.]+s scan=[\d.]+s link=[\d.]+s files=7 command_linking={mode} ",
                         r.stdout, re.M), r.stdout  # fmt: skip
        return json.loads(Path(_lines(r.stdout, "REPORT")[0].split("|", 1)[1]).with_suffix(".json").read_text())

    off = run("off")
    assert (off["commandLinking"], off["linkedShare"], off["overheadShare"]) == (False, round(45 / 98, 3), round(10 / 98, 3))
    on = run("on")
    by = {p["n"]: p["tok"] for p in on["prs"]}
    assert on["commandLinking"] and (on["linkedShare"], on["overheadShare"]) == (round(88 / 98, 3), round(10 / 98, 3))
    assert by[12][5:7] == [10, 40]  # the title (Dec 3); the merger before and after its first call (Dec 4)
    assert by[11][6] == 10  # the merger after `gh pr view 11`
    assert by[10][5] == 3  # the subagent of s1: its parent's PR at that time
