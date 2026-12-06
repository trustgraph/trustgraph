"""`aos-status.sh`'s batchable predicate: what refuses a merge, and what does not."""
from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

import pytest

SKILL = Path(__file__).resolve().parents[1]
SCRIPT = SKILL / "scripts" / "aos-status.sh"

FAKE_GH = f"#!{sys.executable}\n" + r'''import json, os, re, sys
args = sys.argv[1:]
if args[:2] == ["repo", "view"]:
    sys.stdout.write("acme/widgets"); sys.exit(0)
runs = json.loads(os.environ.get("FAKE_CHECK_RUNS", "[]"))
if args[:2] == ["pr", "view"]:
    labels = [{"name": n} for n in json.loads(os.environ.get("FAKE_LABELS", "[]"))]
    # GitHub's shape, kept faithfully: the PR's `statusCheckRollup` carries
    # ONLY the check suites pull_request events created — a workflow_dispatch
    # run on the same sha is not in it (measured on #1396, #1408). It is
    # served here so a script that reads the rollup instead of the sha's
    # check runs is caught by the tests below, not vouched for.
    sys.stdout.write(json.dumps({
        "number": 7,
        "state": os.environ.get("FAKE_STATE", "OPEN"),
        "headRefOid": os.environ.get("FAKE_HEAD", ""),
        "labels": labels,
        "statusCheckRollup": [
            {"name": r["name"], "status": r["status"].upper(),
             "conclusion": (r["conclusion"] or "").upper(),
             "startedAt": r["started_at"], "detailsUrl": r["details_url"]}
            for r in runs if r["event"] == "pull_request"],
    })); sys.exit(0)
if args[:1] == ["api"]:
    # A failure plan for the two CI run reads (#32): FAKE_FAIL_PLAN maps
    # "jobs" or "runs" to a list of answers, one per call, before the real
    # one — an HTTP code (gh's stderr shape, exit 1) or "empty" (exit 0, no
    # output). Every call of either read is logged to FAKE_CALL_LOG.
    kind = "jobs" if "/jobs" in args[1] else "runs" if "/actions/runs?" in args[1] else ""
    if kind and os.environ.get("FAKE_CALL_LOG"):
        with open(os.environ["FAKE_CALL_LOG"], "a") as f:
            f.write(kind + "\n")
    plan = json.loads(os.environ.get("FAKE_FAIL_PLAN") or "{}").get(kind, [])
    if plan:
        log = open(os.environ["FAKE_CALL_LOG"]).read().split()
        n = log.count(kind) - 1
        if n < len(plan):
            if plan[n] == "empty":
                sys.exit(0)
            sys.stderr.write(f"gh: Server Error (HTTP {plan[n]})\n"); sys.exit(1)
    if kind == "runs":
        sys.stdout.write(os.environ.get("FAKE_SHA_RUN", "")); sys.exit(0)
    # `commits/<sha>/check-runs --jq .check_runs[]`: one REST-shaped run per
    # line, every event. `event` is the harness's own key, not GitHub's.
    if "/check-runs" in args[1]:
        for r in runs:
            sys.stdout.write(json.dumps({k: v for k, v in r.items() if k != "event"}) + "\n")
        sys.exit(0)
    # The job-count read: `--jq .total_count`, so emit the FILTERED value.
    # A zero-job success is not a run, and the script refuses on it. A map
    # keyed by run id (FAKE_JOBS_MAP) lets a test give the multiple runs the
    # JOBS-minimum loop can visit different counts; FAKE_JOBS alone is one
    # value for every run.
    if "/jobs" in args[1]:
        jobs_map = json.loads(os.environ.get("FAKE_JOBS_MAP") or "null")
        if jobs_map is not None:
            rid = re.search(r"/runs/(\d+)/jobs", args[1]).group(1)
            sys.stdout.write(str(jobs_map.get(rid, 1)))
        else:
            sys.stdout.write(os.environ.get("FAKE_JOBS", "1"))
        sys.exit(0)
    key = "FAKE_REVIEWS" if "/reviews" in args[1] else "FAKE_COMMENTS"
    for item in json.loads(os.environ.get(key, "[]")):
        sys.stdout.write(json.dumps(item) + "\n")
    sys.exit(0)
sys.exit(1)
'''

HEAD = "a" * 40

# One run, four checks — the jobs the splits made (ADR-0058, ADR-0063). The
# predicate reads ALL: a head green on one and absent on another is a run
# that lost a job, and it refuses. REST shape (`commits/<sha>/check-runs`):
# lower-case values, an unconcluded run's conclusion is null.
def _check(name, conclusion="SUCCESS", status="COMPLETED", started="2026-01-01T09:00:00Z",
           event="pull_request", run=99, id=None):
    return {"name": name, "conclusion": conclusion.lower() or None, "status": status.lower(),
            "started_at": started, "event": event, "id": id,
            "details_url": f"https://github.com/acme/widgets/actions/runs/{run}/job/5"}


CHECKS = ["suites", "runtime", "runtime-2", "sandbox"]
GREEN_RUNS = [_check(c) for c in CHECKS]
TAG = "<!-- @aos action={action} skill=s agent={agent}[r|m:e]@h{extra} -->"


def _tag(action, head=None, agent="ag-1", ids=None):
    extra = f" head={head}" if head else ""
    if ids:
        extra += f" ids={ids}"
    return TAG.format(action=action, agent=agent, extra=extra)


def _c(cid, ts, body, who="someone"):
    return {"id": cid, "created_at": ts, "body": body, "user": {"login": who}}


def _signoff(cid="10", ts="2026-01-01T10:00:00Z"):
    return _c(cid, ts, f"{_tag('signoff', HEAD)}\nLandable.")


@pytest.fixture
def status(tmp_path):
    if shutil.which("jq") is None:
        pytest.skip("jq is a hard dependency of the script under test")
    bindir = tmp_path / "bin"
    bindir.mkdir()
    (bindir / "gh").write_text(FAKE_GH)
    (bindir / "gh").chmod(0o755)

    def run(*flags, comments=None, reviews=None, labels=("ci-signoff",),
            runs=None, head=HEAD, state="OPEN", jobs="1", jobs_map=None, extra_env=None):
        runs = runs if runs is not None else GREEN_RUNS
        env = dict(os.environ,
                   PATH=f"{bindir}{os.pathsep}{os.environ['PATH']}",
                   FAKE_STATE=state, FAKE_HEAD=head,
                   FAKE_LABELS=json.dumps(list(labels)),
                   FAKE_CHECK_RUNS=json.dumps(runs),
                   FAKE_JOBS=jobs,
                   FAKE_JOBS_MAP=json.dumps(jobs_map) if jobs_map is not None else "",
                   FAKE_COMMENTS=json.dumps(comments or []),
                   FAKE_REVIEWS=json.dumps(reviews or []),
                   **(extra_env or {}))
        proc = subprocess.run([str(SCRIPT), "7", *flags], capture_output=True,
                              text=True, env=env)
        return proc, proc.stdout + proc.stderr
    return run


def _row(out, label):
    rows = [ln for ln in out.splitlines() if ln.startswith(label)]
    assert len(rows) == 1, f"expected exactly one {label!r} row:\n{out}"
    return rows[0]


# --- the loosening, and the controls that bound it --------------------------

def test_an_untagged_comment_after_signoff_does_not_refuse(status):
    proc, out = status(comments=[
        _signoff(),
        _c("11", "2026-01-01T11:00:00Z", "CI is running now — the label was not the reason."),
    ])
    assert proc.returncode == 0, out
    assert _row(out, "READY:") == "READY: yes", out


def test_the_untagged_comment_is_named_in_NOTES(status):
    proc, out = status(comments=[
        _signoff(),
        _c("11", "2026-01-01T11:00:00Z", "some prose"),
    ])
    row = _row(out, "NOTES:")
    assert "1 untagged comment(s) since signoff" in row, out
    assert "comment 11" in row, out


def test_a_tagged_act_after_signoff_still_refuses(status):
    proc, out = status(comments=[
        _signoff(),
        _c("11", "2026-01-01T11:00:00Z", f"{_tag('assign')}\nreassigned"),
    ])
    assert proc.returncode == 0, out
    row = _row(out, "READY:")
    assert row.startswith("READY: no"), out
    assert "activity since signoff" in row, out


def test_a_tag_quoted_mid_sentence_is_prose_not_an_act(status):
    proc, out = status(comments=[
        _signoff(),
        _c("11", "2026-01-01T11:00:00Z",
           "As I said, a <!-- @aos action=hold skill=s agent=x --> would stop this."),
    ])
    assert proc.returncode == 0, out
    assert _row(out, "READY:") == "READY: yes", out
    assert "comment 11" in _row(out, "NOTES:"), out


def test_the_review_release_after_signoff_is_still_exempt(status):
    proc, out = status(comments=[
        _signoff(),
        _c("11", "2026-01-01T11:00:00Z", f"{_tag('review-release')}\nreleased"),
    ])
    assert _row(out, "READY:") == "READY: yes", out


def test_an_untagged_comment_BEFORE_the_signoff_is_not_a_note(status):
    proc, out = status(comments=[
        _c("9", "2026-01-01T09:30:00Z", "prose from before"),
        _signoff(),
    ])
    assert _row(out, "NOTES:") == "NOTES: none", out
    assert _row(out, "READY:") == "READY: yes", out


def test_notes_counts_every_untagged_comment_not_just_the_first(status):
    proc, out = status(comments=[
        _signoff(),
        _c("11", "2026-01-01T11:00:00Z", "one"),
        _c("12", "2026-01-01T12:00:00Z", "two"),
    ])
    row = _row(out, "NOTES:")
    assert "2 untagged comment(s) since signoff" in row, out
    assert "comment 11" in row and "comment 12" in row, out


def test_an_untagged_comment_does_not_rescue_a_PR_that_fails_another_arm(status):
    proc, out = status(comments=[
        _signoff(),
        _c("11", "2026-01-01T11:00:00Z", f"{_tag('hold')}\nfixing"),
        _c("12", "2026-01-01T12:00:00Z", "and some prose after it"),
    ])
    row = _row(out, "READY:")
    assert row.startswith("READY: no"), out


# --- the findings/ack ladder, fired for the first time anywhere (#1267) ------

def _finding(cid="5", ts="2026-01-01T09:10:00Z", agent="finder-9"):
    return _c(cid, ts, f"{_tag('finding', head=HEAD, agent=agent)}\n**BLOCKS** — one thing.")


def test_an_open_finding_refuses_through_a_standing_signoff(status):
    proc, out = status(comments=[
        _finding(),
        _signoff(),
    ])
    assert proc.returncode == 0, out
    row = _row(out, "READY:")
    assert row.startswith("READY: no"), out
    assert "open findings 5" in row, out
    assert "activity since signoff" not in row, out
    assert _row(out, "FINDINGS:").startswith("FINDINGS: open=5"), out


def test_one_ack_by_any_other_agent_clears(status):
    proc, out = status(comments=[
        _finding(),
        _c("6", "2026-01-01T09:20:00Z",
           f"{_tag('finding-ack', head=HEAD, agent='impl-2', ids='5')}\nanswered"),
        _signoff(),
    ])
    assert _row(out, "READY:") == "READY: yes", out
    row = _row(out, "FINDINGS:")
    assert "open=none" in row, out
    assert "acked=5" in row, out


# ── #45: a finding-ack after the signoff, at the signed head, is not activity ──
def test_a_finding_ack_after_the_signoff_at_the_signed_head_does_not_void_it(status):
    proc, out = status(comments=[
        _finding(),
        _signoff(),
        _c("11", "2026-01-01T11:00:00Z",
           f"{_tag('finding-ack', head=HEAD, agent='designer-3', ids='5')}\nacked"),
    ])
    assert proc.returncode == 0, out
    assert _row(out, "READY:") == "READY: yes", out
    assert "acked=5" in _row(out, "FINDINGS:"), out


def test_a_finding_ack_after_the_signoff_at_another_head_still_voids_it(status):
    proc, out = status(comments=[
        _finding(),
        _signoff(),
        _c("11", "2026-01-01T11:00:00Z",
           f"{_tag('finding-ack', head='b' * 40, agent='designer-3', ids='5')}\nacked"),
    ])
    row = _row(out, "READY:")
    assert row.startswith("READY: no") and "activity since signoff" in row, out


def test_a_finding_ack_with_no_head_after_the_signoff_still_voids_it(status):
    proc, out = status(comments=[
        _finding(),
        _signoff(),
        _c("11", "2026-01-01T11:00:00Z", f"{_tag('finding-ack', agent='designer-3', ids='5')}\nacked"),
    ])
    row = _row(out, "READY:")
    assert row.startswith("READY: no") and "activity since signoff" in row, out


def test_a_new_finding_after_the_signoff_still_voids_it_even_when_acked(status):
    proc, out = status(comments=[
        _signoff(),
        _finding(cid="11", ts="2026-01-01T11:00:00Z"),
        _c("12", "2026-01-01T11:10:00Z",
           f"{_tag('finding-ack', head=HEAD, agent='impl-2', ids='11')}\nacked"),
    ])
    row = _row(out, "READY:")
    assert row.startswith("READY: no") and "activity since signoff" in row and "11" in row, out


def test_a_self_ack_does_not_clear(status):
    proc, out = status(comments=[
        _finding(agent="finder-9"),
        _c("6", "2026-01-01T09:20:00Z",
           f"{_tag('finding-ack', head=HEAD, agent='finder-9', ids='5')}\nself-cleared"),
        _signoff(),
    ])
    row = _row(out, "READY:")
    assert row.startswith("READY: no"), out
    assert "open findings 5" in row, out


def test_a_self_ack_clears_when_a_later_other_signature_verdict_stands_at_the_same_head(status):
    proc, out = status(comments=[
        _finding(agent="finder-9"),
        _c("6", "2026-01-01T09:20:00Z",
           f"{_tag('finding-ack', head=HEAD, agent='finder-9', ids='5')}\nself-cleared"),
        _c("7", "2026-01-01T09:30:00Z",
           f"{_tag('verdict', head=HEAD, agent='fresh-3')}\n**LGTM** — fresh read confirms."),
        _signoff(),
    ])
    row = _row(out, "READY:")
    assert row == "READY: yes", out


def test_an_ack_naming_a_different_id_does_not_clear(status):
    proc, out = status(comments=[
        _finding(),
        _c("6", "2026-01-01T09:20:00Z",
           f"{_tag('finding-ack', head=HEAD, agent='impl-2', ids='999')}\nanswered another"),
        _signoff(),
    ])
    row = _row(out, "READY:")
    assert row.startswith("READY: no"), out
    assert "open findings 5" in row, out


# --- NOTES carries what a merger needs to judge (#1266 review, note 2) -------

def test_a_note_carries_author_and_first_line(status):
    proc, out = status(comments=[
        _signoff(),
        _c("11", "2026-01-01T11:00:00Z",
           "\n\n**CI is running now** — the label was not the reason.\nmore prose",
           who="owner-1"),
    ])
    row = _row(out, "NOTES:")
    assert "comment 11 by owner-1:" in row, out
    assert "the label was not the reason" in row, out
    assert "more prose" not in row, out


# --- every CI check, every combination that must refuse --------------------
#
# The splits (ADR-0058, ADR-0063) made the merge gate read four checks where
# it read one. Each of these is a state one job can be in while the others
# are green, and the READY row must name the check rather than the set.

def test_every_check_green_is_ready(status):
    proc, out = status(comments=[_signoff()])
    assert proc.returncode == 0, out
    assert _row(out, "READY:") == "READY: yes", out
    row = _row(out, "SIGNOFF:")
    assert "ci=SUCCESS" in row and "checks=[suites=SUCCESS runtime=SUCCESS runtime-2=SUCCESS sandbox=SUCCESS]" in row, out


def test_every_check_absent_is_the_gate_working(status):
    proc, out = status(comments=[_signoff()], runs=[])
    assert proc.returncode == 0, out
    assert _row(out, "READY:") == "READY: yes", out
    assert "ci=ABSENT" in _row(out, "SIGNOFF:"), out


@pytest.mark.parametrize("missing", CHECKS)
def test_one_check_absent_beside_a_green_one_refuses(status, missing):
    runs = [c for c in GREEN_RUNS if c["name"] != missing]
    proc, out = status(comments=[_signoff()], runs=runs)
    assert proc.returncode == 0, out
    row = _row(out, "READY:")
    assert row == f"READY: no ci check {missing} ABSENT", out


@pytest.mark.parametrize("red", CHECKS)
def test_one_check_red_beside_a_green_one_refuses_naming_it(status, red):
    runs = [_check(c["name"], "FAILURE" if c["name"] == red else "SUCCESS")
            for c in GREEN_RUNS]
    proc, out = status(comments=[_signoff()], runs=runs)
    assert _row(out, "READY:") == f"READY: no ci check {red} FAILURE", out


def test_one_check_still_running_beside_a_green_one_refuses(status):
    runs = [_check("suites"), _check("runtime"), _check("runtime-2"),
            _check("sandbox", conclusion="", status="IN_PROGRESS")]
    proc, out = status(comments=[_signoff()], runs=runs)
    assert _row(out, "READY:") == "READY: no ci check sandbox IN_PROGRESS", out


def test_a_skipped_entry_beside_the_real_one_is_ignored_per_check(status):
    runs = GREEN_RUNS + [_check(c, "SKIPPED", started="2026-01-01T09:30:00Z") for c in CHECKS]
    proc, out = status(comments=[_signoff()], runs=runs)
    assert _row(out, "READY:") == "READY: yes", out


@pytest.mark.parametrize("conclusion,state", [
    ("FAILURE", "COMPLETED"), ("CANCELLED", "COMPLETED"), ("SKIPPED", "COMPLETED"),
    ("", "IN_PROGRESS"), ("", "QUEUED")])
def test_the_informational_mac_check_never_moves_the_verdict(status, conclusion, state):
    mac = _check("macos", conclusion, status=state, started="2026-01-01T09:45:00Z", run=3)
    proc, out = status(comments=[_signoff()], runs=GREEN_RUNS + [mac], jobs_map={"99": 4, "3": 0})
    assert _row(out, "READY:") == "READY: yes", out
    row = _row(out, "SIGNOFF:")
    assert "checks=[suites=SUCCESS runtime=SUCCESS runtime-2=SUCCESS sandbox=SUCCESS]" in row and "jobs=4" in row, out


def test_the_check_set_is_the_environments(status, monkeypatch):
    monkeypatch.setenv("AOS_CI_CHECKS", "suites")
    proc, out = status(comments=[_signoff()], runs=[_check("suites")])
    assert _row(out, "READY:") == "READY: yes", out
    assert "checks=[suites=SUCCESS]" in _row(out, "SIGNOFF:"), out


def test_a_check_name_with_spaces_is_named_when_its_words_are_absent(status, monkeypatch):
    monkeypatch.setenv("AOS_CI_CHECKS", "typecheck + unit")
    proc, out = status(comments=[_signoff()], runs=[_check("typecheck + unit"), _check("lint")])
    assert "ci=ABSENT" in _row(out, "SIGNOFF:"), out
    assert proc.stderr.count("'typecheck + unit'") == 1 and "spaces" in proc.stderr, proc.stderr
    assert "lint" not in proc.stderr, proc.stderr


def test_a_spaced_check_the_list_never_named_gets_no_note(status, monkeypatch):
    monkeypatch.setenv("AOS_CI_CHECKS", "build")
    proc, out = status(comments=[_signoff()], runs=[_check("build preview")])
    assert "ci=ABSENT" in _row(out, "SIGNOFF:"), out
    assert "note:" not in proc.stderr, proc.stderr


# --- the sha's check runs, not the PR's rollup (#1408) ------------------------
#
# `statusCheckRollup` carries only the check suites pull_request events
# created. A landing red that was a gate flake gets re-read green on the same
# sha by workflow_dispatch — and that run never reaches the rollup, so the
# signoff stood at an unchanged head with no route back to READY (#1396 at
# e656a80e). The read is the newest concluded run per check on the sha,
# whatever event started it. The harness serves the rollup GitHub would, so
# the first test here fails on a script that still reads it.

def _two_runs(older, newer):
    return [_check("suites", older, started="2026-01-01T09:00:00Z", run=1),
            _check("sandbox", started="2026-01-01T09:00:00Z", run=1),
            _check("runtime", started="2026-01-01T09:00:00Z", run=1),
            _check("runtime-2", started="2026-01-01T09:00:00Z", run=1),
            _check("suites", newer, started="2026-01-01T09:30:00Z",
                   event="workflow_dispatch", run=2),
            _check("sandbox", started="2026-01-01T09:30:00Z",
                   event="workflow_dispatch", run=2),
            _check("runtime", started="2026-01-01T09:30:00Z",
                   event="workflow_dispatch", run=2),
            _check("runtime-2", started="2026-01-01T09:30:00Z",
                   event="workflow_dispatch", run=2)]


def test_a_newer_green_run_on_the_sha_clears_an_older_flake_red(status):
    proc, out = status(comments=[_signoff()], runs=_two_runs("FAILURE", "SUCCESS"))
    assert proc.returncode == 0, out
    assert _row(out, "READY:") == "READY: yes", out
    assert "ci=SUCCESS" in _row(out, "SIGNOFF:"), out


def test_a_newer_red_run_on_the_sha_refuses_over_an_older_green(status):
    proc, out = status(comments=[_signoff()], runs=_two_runs("SUCCESS", "FAILURE"))
    assert proc.returncode == 0, out
    assert _row(out, "READY:") == "READY: no ci check suites FAILURE", out


def test_two_entries_in_the_same_second_break_the_tie_on_id_not_list_order(status):
    # GitHub returns newest-first, so the newer entry (the bigger id) is
    # FIRST in the array here; a bare `sort_by(.started_at)` is a stable sort
    # and would keep that order among ties, so `last` picks the OLDER entry
    # (#1433). The id tie-break must pick the numerically larger id instead.
    runs = [_check("suites", "SUCCESS", started="2026-01-01T09:00:00Z", id=200),
            _check("suites", "FAILURE", started="2026-01-01T09:00:00Z", id=100),
            _check("sandbox", "SUCCESS", started="2026-01-01T09:00:00Z", id=200),
            _check("runtime", "SUCCESS", started="2026-01-01T09:00:00Z", id=200),
            _check("runtime-2", "SUCCESS", started="2026-01-01T09:00:00Z", id=200)]
    proc, out = status(comments=[_signoff()], runs=runs)
    assert proc.returncode == 0, out
    assert _row(out, "READY:") == "READY: yes", out


def test_a_newer_green_run_with_zero_jobs_does_not_clear(status):
    proc, out = status(comments=[_signoff()], runs=_two_runs("FAILURE", "SUCCESS"), jobs="0")
    assert proc.returncode == 0, out
    assert _row(out, "READY:") == "READY: no ci run reported 0 jobs", out


def test_the_jobs_minimum_is_taken_across_the_runs_the_checks_resolved_to(status):
    # `suites` and `sandbox` need not resolve to the same run (#1428): here
    # run 2's `sandbox` entry is SKIPPED, so that check falls back to run 1 —
    # RUNIDS ends up {1, 2}, and the loop must fetch BOTH runs' job counts
    # and keep the smaller, not just the last one it happened to read.
    runs = [_check("suites", "SUCCESS", started="2026-01-01T09:00:00Z", run=1),
            _check("sandbox", "SUCCESS", started="2026-01-01T09:00:00Z", run=1),
            _check("runtime", "SUCCESS", started="2026-01-01T09:00:00Z", run=1),
            _check("runtime-2", "SUCCESS", started="2026-01-01T09:00:00Z", run=1),
            _check("suites", "SUCCESS", started="2026-01-01T09:30:00Z",
                   event="workflow_dispatch", run=2),
            _check("sandbox", "SKIPPED", started="2026-01-01T09:30:00Z",
                   event="workflow_dispatch", run=2),
            _check("runtime", "SKIPPED", started="2026-01-01T09:30:00Z",
                   event="workflow_dispatch", run=2),
            _check("runtime-2", "SKIPPED", started="2026-01-01T09:30:00Z",
                   event="workflow_dispatch", run=2)]
    proc, out = status(comments=[_signoff()], runs=runs, jobs_map={"1": 0, "2": 5})
    assert proc.returncode == 0, out
    assert _row(out, "READY:") == "READY: no ci run reported 0 jobs", out


def test_the_jobs_minimum_is_taken_not_the_last_run_read(status):
    # Same shape as above with the zero on the FIRST-visited run instead of
    # the last: last-wins would read run 2's 5 and clear, so this case is
    # red under last-wins and green only under an actual minimum.
    runs = [_check("suites", "SUCCESS", started="2026-01-01T09:00:00Z", run=1),
            _check("sandbox", "SUCCESS", started="2026-01-01T09:00:00Z", run=1),
            _check("runtime", "SUCCESS", started="2026-01-01T09:00:00Z", run=1),
            _check("runtime-2", "SUCCESS", started="2026-01-01T09:00:00Z", run=1),
            _check("suites", "SUCCESS", started="2026-01-01T09:30:00Z",
                   event="workflow_dispatch", run=2),
            _check("sandbox", "SKIPPED", started="2026-01-01T09:30:00Z",
                   event="workflow_dispatch", run=2),
            _check("runtime", "SKIPPED", started="2026-01-01T09:30:00Z",
                   event="workflow_dispatch", run=2),
            _check("runtime-2", "SKIPPED", started="2026-01-01T09:30:00Z",
                   event="workflow_dispatch", run=2)]
    proc, out = status(comments=[_signoff()], runs=runs, jobs_map={"1": 5, "2": 0})
    assert proc.returncode == 0, out
    assert _row(out, "READY:") == "READY: no ci run reported 0 jobs", out


# --- the signoff-head exemption, and the arms it must not move ---------------
#
# The merger bring-forward moves the head to a merge commit no signoff can
# name, so the staleness arm refuses a shape pr-protocol explicitly covers, and
# it refuses it FIRST — every arm after it is skipped. `--exempt-head` lets the
# one caller that can prove that shape on the forge say so. It is a loosening
# of the merge gate, so what is pinned here is mostly what it must NOT loosen.

MERGE = "b" * 40  # the bring-forward merge: the signoff head is its first parent


def test_the_exempt_head_counts_as_current(status):
    proc, out = status("--exempt-head", HEAD, head=MERGE, comments=[_signoff()])
    assert proc.returncode == 0, out
    assert _row(out, "READY:") == "READY: yes", out


def test_without_the_flag_the_same_head_still_refuses(status):
    proc, out = status(head=MERGE, comments=[_signoff()])
    assert "pushed since signoff" in _row(out, "READY:"), out


def test_a_headless_signoff_tag_does_not_read_current_without_the_flag(status):
    # `_signoff()`'s tag always carries a real head=; that sha can never equal
    # $exempt's default "", so it cannot exercise the `$exempt != ""` guard.
    # A tag with NO head= (`.tag.head // ""` -> "") is the one shape that can:
    # without the guard, "" == "" reads CURRENT with no --exempt-head at all.
    headless = _c("10", "2026-01-01T10:00:00Z", f"{_tag('signoff')}\nLandable.")
    proc, out = status(head=MERGE, comments=[headless])
    assert "pushed since signoff" in _row(out, "READY:"), out


def test_a_sha_the_exemption_does_not_name_still_refuses(status):
    proc, out = status("--exempt-head", "e" * 40, head=MERGE, comments=[_signoff()])
    assert "pushed since signoff" in _row(out, "READY:"), out


def test_the_exemption_moves_the_head_test_and_nothing_else(status):
    proc, out = status("--exempt-head", HEAD, head=MERGE, comments=[
        _signoff(),
        _c("11", "2026-01-01T11:00:00Z", f"{_tag('assign')}\nreassigned"),
    ])
    assert "activity since signoff" in _row(out, "READY:"), out


def test_the_exemption_does_not_reach_an_open_finding(status):
    proc, out = status("--exempt-head", HEAD, head=MERGE, comments=[
        _c("8", "2026-01-01T08:00:00Z", f"{_tag('finding')}\none thing"),
        _signoff(),
    ])
    assert "open findings 8" in _row(out, "READY:"), out


def test_the_exemption_does_not_reach_a_reopen(status):
    proc, out = status("--exempt-head", HEAD, head=MERGE, comments=[
        _signoff(),
        _c("11", "2026-01-01T11:00:00Z", f"{_tag('reopen')}\nback to review"),
    ])
    assert "reopened after signoff" in _row(out, "READY:"), out


def test_a_sha_shaped_argument_is_the_only_thing_the_flag_takes(status):
    proc, out = status("--exempt-head", "not-a-sha", head=MERGE, comments=[_signoff()])
    assert proc.returncode == 2 and "must be a sha" in out, out


# --- the CLAIM row: liveness is per seat (#1776 rows 8 and 1) ----------------

def _claim(cid, ts, agent, action="review-claim"):
    return _c(cid, ts, f"{_tag(action, agent=agent)}\n{action} by {agent}")


def test_a_pr_nobody_claimed_says_none(status):
    proc, out = status(comments=[_signoff()])
    assert proc.returncode == 0, out
    assert _row(out, "CLAIM:") == "CLAIM: none", out


def test_a_standing_claim_is_named_with_its_agent(status):
    proc, out = status(comments=[
        _claim("1", "2026-01-01T08:00:00Z", "rev-7-mac"), _signoff()])
    row = _row(out, "CLAIM:")
    assert "agent=rev-7-mac" in row and "(comment 1)" in row, row


def test_a_release_by_another_seat_leaves_the_first_claim_standing(status):
    # The #1786 shape: seat b claimed its own parallel read and released it.
    proc, out = status(comments=[
        _claim("1", "2026-01-01T08:00:00Z", "rev-7-mac"),
        _claim("2", "2026-01-01T08:30:00Z", "rev-7-lin"),
        _claim("3", "2026-01-01T09:00:00Z", "rev-7-lin", "review-release"),
        _signoff(),
    ])
    row = _row(out, "CLAIM:")
    assert "agent=rev-7-mac" in row, row
    assert "rev-7-lin" not in row, row


def test_a_seat_releasing_its_own_claim_leaves_no_live_claim(status):
    proc, out = status(comments=[
        _claim("1", "2026-01-01T08:00:00Z", "rev-7-mac"),
        _claim("2", "2026-01-01T09:00:00Z", "rev-7-mac", "review-release"),
        _signoff(),
    ])
    assert _row(out, "CLAIM:") == "CLAIM: none", out


def test_a_release_by_an_agent_that_never_claimed_clears_every_claim(status):
    # pr-protocol: the coordinator recovers a dead reviewer by releasing under
    # its OWN signature. It never claims, so it still nulls what it recovers.
    proc, out = status(comments=[
        _claim("1", "2026-01-01T08:00:00Z", "rev-7-mac"),
        _claim("2", "2026-01-01T09:00:00Z", "coord-1", "review-release"),
        _signoff(),
    ])
    assert _row(out, "CLAIM:") == "CLAIM: none", out


# --- round-start ------------------------------------------------------------

def test_round_start_is_a_recognized_action(status):
    proc, out = status(comments=[
        _c("8", "2026-01-01T08:00:00Z", f"{_tag('round-start', HEAD)}\nround 2"),
        _signoff(),
    ])
    assert proc.returncode == 0, out
    assert "unrecognized @aos action" not in out, out


def test_a_round_start_after_a_signoff_refuses_the_merge(status):
    # Not exempted like `review-release`: nothing mandates a round-start after
    # a signoff, so one standing there is work that genuinely resumed.
    proc, out = status(comments=[
        _signoff(),
        _c("11", "2026-01-01T11:00:00Z", f"{_tag('round-start', HEAD)}\nround 4"),
    ])
    assert "activity since signoff" in _row(out, "READY:"), out


# --- the HOLD row: a hold is per seat too (#1776 row 6) ----------------------

def _sig(agent):
    """The full signature `TAG` builds — what an `agent=` or a `for=` carries."""
    return f"{agent}[r|m:e]@h"


def _hold(cid, ts, agent, action="hold", for_=None):
    extra = f" for={_sig(for_)}" if for_ else ""
    tag = TAG.format(action=action, agent=agent, extra=extra)
    return _c(cid, ts, f"{tag}\n{action} by {agent}")


def test_a_pr_nobody_held_says_none(status):
    proc, out = status(comments=[_signoff()])
    assert proc.returncode == 0, out
    assert _row(out, "HOLD:") == "HOLD: none", out


def test_a_clear_by_another_seat_leaves_the_first_hold_standing(status):
    proc, out = status(comments=[
        _hold("1", "2026-01-01T08:00:00Z", "imp-a"),
        _hold("2", "2026-01-01T08:30:00Z", "imp-b"),
        _hold("3", "2026-01-01T09:00:00Z", "imp-b", "hold-clear"),
        _signoff(),
    ])
    row = _row(out, "HOLD:")
    assert "agent=imp-a" in row, row
    assert "hold standing" in _row(out, "READY:") and "imp-a" in _row(out, "READY:"), out


def test_a_seat_clearing_its_own_hold_frees_the_pr(status):
    proc, out = status(comments=[
        _hold("1", "2026-01-01T08:00:00Z", "imp-a"),
        _hold("2", "2026-01-01T09:00:00Z", "imp-a", "hold-clear"),
        _signoff(),
    ])
    assert _row(out, "READY:") == "READY: yes", out


def test_a_clear_by_an_agent_that_never_held_clears_every_hold(status):
    # pr-protocol: the coordinator recovers a dead implementer by clearing
    # under its OWN signature. It never holds, so it still nulls what it
    # recovers.
    proc, out = status(comments=[
        _hold("1", "2026-01-01T08:00:00Z", "imp-a"),
        _hold("2", "2026-01-01T08:30:00Z", "imp-b"),
        _hold("3", "2026-01-01T09:00:00Z", "coord-1", "hold-clear"),
        _signoff(),
    ])
    assert _row(out, "READY:") == "READY: yes", out


def test_a_clear_before_the_hold_it_names_does_not_reach_forward(status):
    proc, out = status(comments=[
        _hold("1", "2026-01-01T08:00:00Z", "coord-1", "hold-clear"),
        _hold("2", "2026-01-01T09:00:00Z", "imp-a"),
        _signoff(),
    ])
    assert "hold standing" in _row(out, "READY:") and "imp-a" in _row(out, "READY:"), out


# --- `for=`: a recovery act that names one seat nulls only that seat --------

def test_a_release_for_one_seat_leaves_the_other_claim_live(status):
    proc, out = status(comments=[
        _claim("1", "2026-01-01T08:00:00Z", "rev-7-mac"),
        _claim("2", "2026-01-01T08:30:00Z", "rev-7-lin"),
        _c("3", "2026-01-01T09:00:00Z",
           f"{TAG.format(action='review-release', agent='coord-1', extra=f' for={_sig("rev-7-lin")}')}\nrecovering"),
        _signoff(),
    ])
    row = _row(out, "CLAIM:")
    assert "agent=rev-7-mac" in row, row
    assert "rev-7-lin" not in row, row


def test_a_clear_for_one_seat_leaves_the_other_hold_standing(status):
    proc, out = status(comments=[
        _hold("1", "2026-01-01T08:00:00Z", "imp-a"),
        _hold("2", "2026-01-01T08:30:00Z", "imp-b"),
        _hold("3", "2026-01-01T09:00:00Z", "coord-1", "hold-clear", for_="imp-b"),
        _signoff(),
    ])
    row = _row(out, "HOLD:")
    assert "agent=imp-a" in row, row
    assert "imp-b" not in row, row


def test_a_for_naming_a_seat_that_never_claimed_nulls_nothing(status):
    proc, out = status(comments=[
        _claim("1", "2026-01-01T08:00:00Z", "rev-7-mac"),
        _c("2", "2026-01-01T09:00:00Z",
           f"{TAG.format(action='review-release', agent='coord-1', extra=f' for={_sig("rev-7-lin")}')}\nrecovering"),
        _signoff(),
    ])
    assert "agent=rev-7-mac" in _row(out, "CLAIM:"), out


# --- the refusal names the one flag that answers it -------------------------

def test_the_stale_signoff_refusal_names_the_exemption(status):
    proc, out = status(head=MERGE, comments=[_signoff()])
    assert "--exempt-head" in _row(out, "READY:"), out


# --- a transient API failure is retried, not an answer (#32) ---------------
#
# The two CI run reads are single calls. One 502 used to stop a merge batch on
# a green PR. A 5xx or an empty answer is tried again; a 4xx is not.

def _retry(status, tmp_path, plan, runs=None, sha_run=""):
    log = tmp_path / "calls.log"
    log.write_text("")
    proc, out = status(comments=[_signoff()], runs=runs, extra_env={
        "AOS_STATUS_RETRY_SLEEPS": "0 0", "FAKE_CALL_LOG": str(log),
        "FAKE_FAIL_PLAN": json.dumps(plan), "FAKE_SHA_RUN": sha_run})
    return proc, out, log.read_text().split()


def test_a_502_on_the_job_count_read_is_retried_and_certifies(status, tmp_path):
    proc, out, calls = _retry(status, tmp_path, {"jobs": ["502"]})
    assert proc.returncode == 0, out
    assert "INSTRUMENT" not in out, out
    assert _row(out, "READY:") == "READY: yes", out
    assert calls.count("jobs") == 2, calls


def test_an_empty_job_count_answer_is_retried(status, tmp_path):
    proc, out, calls = _retry(status, tmp_path, {"jobs": ["empty", "503"]})
    assert proc.returncode == 0, out
    assert _row(out, "READY:") == "READY: yes", out
    assert calls.count("jobs") == 3, calls


def test_a_502_on_every_try_is_INSTRUMENT_on_the_first_stderr_line(status, tmp_path):
    proc, out, calls = _retry(status, tmp_path, {"jobs": ["502", "502", "502"]})
    assert proc.returncode == 2, out
    first = proc.stderr.splitlines()[0]
    assert first.startswith("INSTRUMENT aos-status.sh: cannot read the job count of run 99"), proc.stderr
    assert "HTTP 502" in first and "after 3 tries" in first, first
    assert calls.count("jobs") == 3, calls


def test_a_4xx_on_the_job_count_read_is_INSTRUMENT_with_no_retry(status, tmp_path):
    proc, out, calls = _retry(status, tmp_path, {"jobs": ["404"]})
    assert proc.returncode == 2, out
    assert "HTTP 404" in proc.stderr and "not retried" in proc.stderr, proc.stderr
    assert calls.count("jobs") == 1, calls


def _no_run_url(c):
    return {**c, "details_url": ""}


def test_a_502_on_the_head_sha_runs_read_is_retried_and_certifies(status, tmp_path):
    runs = [_no_run_url(c) for c in GREEN_RUNS]
    proc, out, calls = _retry(status, tmp_path, {"runs": ["502"]}, runs=runs, sha_run="99")
    assert proc.returncode == 0, out
    assert _row(out, "READY:") == "READY: yes", out
    assert calls.count("runs") == 2 and calls.count("jobs") == 1, calls


def test_a_4xx_on_the_head_sha_runs_read_is_INSTRUMENT_with_no_retry(status, tmp_path):
    runs = [_no_run_url(c) for c in GREEN_RUNS]
    proc, out, calls = _retry(status, tmp_path, {"runs": ["403"]}, runs=runs, sha_run="99")
    assert proc.returncode == 2, out
    assert "no workflow run resolves" in proc.stderr and "HTTP 403" in proc.stderr, proc.stderr
    assert calls.count("runs") == 1, calls
