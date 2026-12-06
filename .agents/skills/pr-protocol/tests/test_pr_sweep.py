"""`pr-sweep.sh`: the coordinator's tick — the findings column and the claim timeout."""
from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
from datetime import datetime, timedelta, timezone
from pathlib import Path

import pytest

SKILL = Path(__file__).resolve().parents[1]
SCRIPT = SKILL / "scripts" / "pr-sweep.sh"

# The GraphQL window the script asks for. A test that fills it is testing the
# "the window came back full, so it cannot say none" arm.
WINDOW = 40

FAKE_GH = f"#!{sys.executable}\n" + r'''import os, sys
if os.environ.get("FAKE_GH_HINT"):
    sys.stderr.write("hint: if you need to wait, use this instead of polling:\n")
args = sys.argv[1:]
if args[:2] == ["api", "graphql"]:
    sys.stdout.write(open(os.environ["FAKE_GQL"]).read())
    sys.exit(0)
sys.stderr.write("fake gh: unhandled " + " ".join(args) + "\n")
sys.exit(1)
'''

# primary-dirty.sh's stand-in: prints $FAKE_PRIMARY (if set) and exits $FAKE_PRIMARY_RC. With $FAKE_PRIMARY_LOG,
# it appends one line per call there (one call per sweep tick).
FAKE_PRIMARY = f"#!{sys.executable}\n" + r'''import os, sys
if os.environ.get("FAKE_PRIMARY_LOG"):
    open(os.environ["FAKE_PRIMARY_LOG"], "a").write("tick\n")
line = os.environ.get("FAKE_PRIMARY", "")
if line:
    print(line)
sys.exit(int(os.environ.get("FAKE_PRIMARY_RC", "0")))
'''

FAKE_STATUS = f"#!{sys.executable}\n" + r'''import json, os, sys
with open(os.environ["FAKE_LOG"], "a") as log:
    log.write("status " + sys.argv[1] + "\n")
answers = json.load(open(os.environ["FAKE_STATUS"]))
a = answers.get(sys.argv[1], {})
print("HEAD: %s OPEN" % ("a" * 40))
print("FINDINGS: open=%s acked=none" % a.get("open", "none"))
print("READY: %s" % a.get("ready", "no signoff tag absent"))
sys.exit(a.get("rc", 0))
'''


def ago(minutes: int) -> str:
    return (datetime.now(timezone.utc) - timedelta(minutes=minutes)).strftime(
        "%Y-%m-%dT%H:%M:%SZ")


def tag(action: str, extra: str = "", agent: str = "t", skill: str = "t") -> str:
    """A protocol comment body. Assembled, never pasted: a whole live tag in a
    source file is a tag the readers match wherever they meet it."""
    return "<!-- @" + "aos action=%s skill=%s agent=%s[t|t:t]@t %s-->\nbody" % (
        action, skill, agent, extra)


def sig(agent: str) -> str:
    """The full signature `tag` builds — what an `agent=` or a `for=` carries."""
    return f"{agent}[t|t:t]@t"


def comment(action: str, minutes: int, extra: str = "", agent: str = "t",
            text: str = "body", skill: str = "t") -> dict:
    return {"createdAt": ago(minutes),
            "body": (tag(action, extra, agent, skill).replace("\nbody", "\n" + text)
                     if action else text)}


REQUIRED = ("suites", "runtime", "runtime-2", "sandbox")


def run_ctx(name: str, conclusion: str | None = "SUCCESS", minutes: int = 5) -> dict:
    """A CheckRun rollup context; `conclusion=None` is a run still queued or running."""
    return {"name": name, "conclusion": conclusion,
            "status": "COMPLETED" if conclusion else "IN_PROGRESS",
            "startedAt": ago(minutes)}


# GitHub's combined `state`, which counts every check, the informational
# `macos` included; the sweep must not read it. Served so a regression to it
# is caught, not vouched for.
def _combined(contexts):
    concl = [c["conclusion"] for c in contexts]
    if any(c not in (None, "SUCCESS", "SKIPPED", "NEUTRAL") for c in concl):
        return "FAILURE"
    return "PENDING" if None in concl else "SUCCESS"


def pr_node(number: int, *, draft=False, labels=(), comments=(), head_min=10,
            checks=None, total=None, mergeable="MERGEABLE") -> dict:
    contexts = list(checks) if checks is not None else [run_ctx(n) for n in REQUIRED]
    return {
        "number": number,
        "isDraft": draft,
        "mergeable": mergeable,
        "labels": {"nodes": [{"name": n} for n in labels]},
        "commits": {"nodes": [{"commit": {
            "oid": "%040x" % number,
            "committedDate": ago(head_min),
            "statusCheckRollup": {"state": _combined(contexts),
                                  "contexts": {"totalCount": total if total is not None else len(contexts),
                                             "nodes": contexts}}}}]},
        "comments": {"nodes": list(comments)},
    }


def header_lines() -> list[str]:
    """The contiguous comment block under the shebang — what `--help` is for."""
    out = []
    for i, line in enumerate(SCRIPT.read_text().splitlines()):
        if i == 0:
            continue
        if not line.startswith("#"):
            break
        out.append(line)
    return out


def test_help_prints_every_header_line(_=None):
    # Derived, never a line range: the header grows and a hard-numbered `sed`
    # then ends the help mid-sentence, which is how the WATCH-ERROR note and
    # the protocol pointer went missing from the one surface a seat reads.
    proc = subprocess.run([str(SCRIPT), "--help"], capture_output=True, text=True)
    assert proc.returncode == 0, proc.stderr
    missing = [ln for ln in header_lines() if ln not in proc.stdout]
    assert not missing, missing


def test_the_query_asks_for_the_window_the_screen_assumes():
    # The silent direction: shrink the query and a full window stops forcing
    # the ask, so `findings=none` becomes a false negative on a long thread.
    src = SCRIPT.read_text()
    assert "comments(last:%d)" % WINDOW in src, "the GraphQL window moved"
    assert "COMMENT_WINDOW=%d" % WINDOW in src, "the screen's window moved"


@pytest.fixture
def sweep(tmp_path):
    if shutil.which("jq") is None:
        pytest.skip("jq is a hard dependency of the script under test")
    bindir = tmp_path / "bin"
    bindir.mkdir()
    for name, body in (("gh", FAKE_GH), ("status", FAKE_STATUS), ("primary", FAKE_PRIMARY)):
        (bindir / name).write_text(body)
        (bindir / name).chmod(0o755)
    log = tmp_path / "calls.log"
    state = tmp_path / "sweep.state"

    def run(nodes, status=None, env_extra=None, status_missing=False, args=(), ticks=None):
        gql = tmp_path / "gql.json"
        gql.write_text(json.dumps(
            {"data": {"repository": {"pullRequests": {"nodes": list(nodes)}}}}))
        (tmp_path / "status.json").write_text(json.dumps(status or {}))
        log.write_text("")
        env = dict(os.environ,
                   PATH=f"{bindir}{os.pathsep}{os.environ['PATH']}",
                   GH_REPO="acme/widgets",
                   FAKE_GQL=str(gql), FAKE_LOG=str(log),
                   FAKE_STATUS=str(tmp_path / "status.json"),
                   AOS_STATUS_SH=str(tmp_path / "absent" if status_missing
                                     else bindir / "status"),
                   AOS_PRIMARY_DIRTY_SH=str(bindir / "primary"),
                   AOS_SWEEP_STATE=str(state))
        env.update(env_extra or {})
        # ticks: a --poll run never ends by itself; AOS_SWEEP_TICKS ends it after exactly that many ticks.
        if ticks:
            env["AOS_SWEEP_TICKS"] = str(ticks)
        proc = subprocess.run([str(SCRIPT), *args], capture_output=True, text=True, env=env)
        return proc, proc.stdout, log.read_text().splitlines(), state

    return run


def field(out: str, pr: int, name: str) -> str:
    line = next(ln for ln in out.splitlines() if ln.startswith(f"PR|{pr}|"))
    return next(p.split("=", 1)[1] for p in line.split("|") if p.startswith(name + "="))


def test_an_open_finding_is_on_the_line_without_the_seat_asking(sweep):
    proc, out, calls, _ = sweep(
        [pr_node(7, comments=[comment("review-claim", 20), comment("finding", 5)])],
        status={"7": {"open": "5584475495"}})
    assert proc.returncode == 0, proc.stderr
    assert field(out, 7, "findings") == "5584475495", out
    assert calls == ["status 7"], calls


def test_a_thread_with_no_finding_never_pays_for_the_predicate(sweep):
    proc, out, calls, _ = sweep(
        [pr_node(7, comments=[comment("review-claim", 20), comment("hold", 5)])])
    assert proc.returncode == 0, proc.stderr
    assert field(out, 7, "findings") == "none", out
    assert calls == [], "a window with no finding in it answers itself"


def test_a_full_comment_window_cannot_say_none_so_it_asks(sweep):
    proc, out, calls, _ = sweep(
        [pr_node(7, comments=[comment("", 30 + i) for i in range(WINDOW)])],
        status={"7": {"open": "88,99"}})
    assert proc.returncode == 0, proc.stderr
    assert field(out, 7, "findings") == "88,99", out
    assert calls == ["status 7"], calls


def test_a_broken_predicate_read_says_err_never_none(sweep):
    proc, out, _, _ = sweep(
        [pr_node(7, comments=[comment("finding", 5)])], status={"7": {"rc": 2}})
    assert proc.returncode == 0, proc.stderr
    assert field(out, 7, "findings") == "err", out


def test_an_absent_predicate_says_err_and_the_watch_error_names_it(sweep):
    proc, out, _, _ = sweep([pr_node(7, comments=[comment("finding", 5)])],
                            status_missing=True)
    assert field(out, 7, "findings") == "err", out
    assert "aos-status-unavailable" in out, out


def test_an_unsigned_pr_still_reports_ready_as_unasked(sweep):
    # The findings read must not turn the READY column into an answer the
    # cheap screen never authorized: only a standing signoff tag does that.
    proc, out, _, _ = sweep([pr_node(7, comments=[comment("finding", 5)])],
                            status={"7": {"open": "88"}})
    assert field(out, 7, "ready") == "-", out


def test_a_new_finding_is_a_material_change_the_monitor_wakes_on(sweep):
    _, _, _, state = sweep([pr_node(7, comments=[comment("finding", 5)])],
                           status={"7": {"open": "88"}})
    assert "88" in state.read_text(), state.read_text()


def test_a_claim_younger_than_the_default_hour_is_not_a_dead_agent(sweep):
    proc, out, _, _ = sweep([pr_node(7, comments=[comment("review-claim", 45)])])
    assert out.startswith("PR|7|REVIEW|") is False, out
    assert "|TIMEOUT|" not in out, "full-rigor rounds run 30-60 minutes"


def test_a_claim_past_the_default_hour_is_a_timeout(sweep):
    proc, out, _, _ = sweep([pr_node(7, comments=[comment("review-claim", 61)])])
    assert "PR|7|TIMEOUT|" in out, out


# --- claim liveness is per seat (#1776 row 8) --------------------------------

def test_a_release_by_another_seat_leaves_the_first_claim_live(sweep):
    # Measured: seat B released its OWN parallel read and both readers then
    # read seat A, whose claim still stood, as unclaimed.
    proc, out, _, _ = sweep([pr_node(7, comments=[
        comment("review-claim", 30, agent="a"),
        comment("review-claim", 20, agent="b"),
        comment("review-release", 5, agent="b"),
    ])])
    assert proc.returncode == 0, proc.stderr
    assert "PR|7|REVIEW|" not in out, "seat a's claim still stands"
    assert "PR|7|QUIET|" in out, out


def test_a_seat_releasing_its_own_claim_still_frees_the_pr(sweep):
    proc, out, _, _ = sweep([pr_node(7, comments=[
        comment("review-claim", 30, agent="a"),
        comment("review-release", 5, agent="a"),
    ])])
    assert "PR|7|REVIEW|" in out, out


def test_a_coordinator_release_still_clears_a_claim_it_never_made(sweep):
    # pr-protocol: a coordinator recovering a dead reviewer posts the release
    # under its OWN signature. It never claims, so it still nulls everything.
    proc, out, _, _ = sweep([pr_node(7, comments=[
        comment("review-claim", 90, agent="a"),
        comment("review-release", 5, agent="coord"),
    ])])
    assert "PR|7|REVIEW|" in out, out


def test_a_round_start_restarts_the_claim_clock(sweep):
    proc, out, _, _ = sweep([pr_node(7, comments=[
        comment("review-claim", 90, agent="a"),
        comment("round-start", 5, agent="a"),
    ])])
    assert "|TIMEOUT|" not in out, "a round in flight is not a dead seat"


@pytest.mark.parametrize("taken", ["hold", "review-claim"])
def test_a_newer_coordinator_act_restarts_the_clock(sweep, taken):
    proc, out, _, _ = sweep([pr_node(7, comments=[
        comment(taken, 90, agent="a"),
        comment("finding", 10, agent="coord", skill="pr-coordinator"),
    ])])
    assert "|TIMEOUT|" not in out, "a seat the coordinator is ruling for is not a dead one"


@pytest.mark.parametrize("taken", ["hold", "review-claim"])
def test_an_older_coordinator_act_or_another_seats_act_does_not(sweep, taken):
    proc, out, _, _ = sweep([pr_node(7, comments=[
        comment("finding", 100, agent="coord", skill="pr-coordinator"),
        comment(taken, 90, agent="a"),
        comment("finding", 10, agent="b", skill="pr-review-owner"),
    ])])
    assert "PR|7|TIMEOUT|" in out, out


@pytest.mark.parametrize("taken", ["hold", "review-claim"])
def test_a_coordinator_act_for_another_seat_does_not_restart_this_ones_clock(sweep, taken):
    proc, out, _, _ = sweep([pr_node(7, comments=[
        comment(taken, 90, agent="a"),
        comment("finding", 10, agent="coord", skill="pr-coordinator", extra="for=" + sig("b") + " "),
    ])])
    assert "PR|7|TIMEOUT|" in out, out


def test_a_round_start_by_another_seat_does_not_rescue_the_claim(sweep):
    proc, out, _, _ = sweep([pr_node(7, comments=[
        comment("review-claim", 90, agent="a"),
        comment("round-start", 5, agent="b"),
    ])])
    assert "PR|7|TIMEOUT|" in out, out


# --- a conflict answered by the implementer routes a resolution verify -------

CONFLICT = ("update-branch refused: this branch conflicts with main in "
            "the PR's own files — a.py — the implementer resolves it")


def test_a_conflict_reopen_the_implementer_answered_is_RESOLVED(sweep):
    proc, out, _, _ = sweep([pr_node(7, comments=[
        comment("signoff", 60),
        comment("reopen", 30, text=CONFLICT),
        comment("hold", 20),
        comment("hold-clear", 5),
    ])])
    assert proc.returncode == 0, proc.stderr
    assert "PR|7|RESOLVED|" in out, out


# The literal phrase is a wire token (round-2 finding 7): a batch on any base
# posts the SAME "conflicts with main", and names its real base in a
# separate sentence the matcher never reads.
NON_MAIN_CONFLICT = ("update-branch refused: this branch conflicts with main "
                      "in the PR's own files — a.py — the implementer "
                      "resolves it. base: feat/one-cli")


def test_a_conflict_reopen_naming_a_non_main_base_is_still_RESOLVED(sweep):
    proc, out, _, _ = sweep([pr_node(7, comments=[
        comment("signoff", 60),
        comment("reopen", 30, text=NON_MAIN_CONFLICT),
        comment("hold", 20),
        comment("hold-clear", 5),
    ])])
    assert proc.returncode == 0, proc.stderr
    assert "PR|7|RESOLVED|" in out, out


def test_a_conflict_reopen_nobody_has_answered_yet_is_not_RESOLVED(sweep):
    proc, out, _, _ = sweep([pr_node(7, comments=[
        comment("signoff", 60),
        comment("reopen", 30, text=CONFLICT),
    ])])
    assert "PR|7|RESOLVED|" not in out, out
    assert "PR|7|REVIEW|" in out, out


def test_a_reopen_naming_no_conflict_is_a_round_not_a_resolution(sweep):
    proc, out, _, _ = sweep([pr_node(7, comments=[
        comment("signoff", 60),
        comment("reopen", 30, text="the suite went red on the merged head"),
        comment("hold", 20),
        comment("hold-clear", 5),
    ])])
    assert "PR|7|RESOLVED|" not in out, out


def test_a_hold_clear_that_predates_the_conflict_reopen_is_not_the_answer(sweep):
    proc, out, _, _ = sweep([pr_node(7, comments=[
        comment("hold", 70),
        comment("hold-clear", 65),
        comment("signoff", 60),
        comment("reopen", 30, text=CONFLICT),
    ])])
    assert "PR|7|RESOLVED|" not in out, out


# --- a hold is live per seat too, and `for=` names the seat a recovery nulls -

def test_a_clear_by_another_seat_leaves_the_first_hold_standing(sweep):
    proc, out, _, _ = sweep([pr_node(7, comments=[
        comment("hold", 90, agent="a"),
        comment("hold", 80, agent="b"),
        comment("hold-clear", 5, agent="b"),
    ])])
    assert "PR|7|TIMEOUT|" in out, out


def test_a_seat_clearing_its_own_hold_frees_the_pr(sweep):
    proc, out, _, _ = sweep([pr_node(7, comments=[
        comment("hold", 90, agent="a"),
        comment("hold-clear", 5, agent="a"),
    ])])
    assert "|TIMEOUT|" not in out, out


def test_a_release_for_one_seat_leaves_the_other_claim_live(sweep):
    proc, out, _, _ = sweep([pr_node(7, comments=[
        comment("review-claim", 90, agent="a"),
        comment("review-claim", 80, agent="b"),
        comment("review-release", 5, agent="coord", extra="for=%s " % sig("b")),
    ])])
    assert "PR|7|TIMEOUT|" in out, "seat a's claim still stands, and it is an hour old"


def test_a_clear_for_one_seat_leaves_the_other_hold_standing(sweep):
    proc, out, _, _ = sweep([pr_node(7, comments=[
        comment("hold", 90, agent="a"),
        comment("hold", 80, agent="b"),
        comment("hold-clear", 5, agent="coord", extra="for=%s " % sig("b")),
    ])])
    assert "PR|7|TIMEOUT|" in out, out


# --- an unanswered question on the thread ------------------------------------


def test_an_untagged_question_left_unanswered_is_a_QUESTION(sweep):
    proc, out, _, _ = sweep([pr_node(7, comments=[
        comment("review-claim", 40), comment("", 20, text="A or B for the fork?")])])
    assert proc.returncode == 0, proc.stderr
    assert "PR|7|QUESTION|" in out, out


def test_a_question_younger_than_the_limit_is_not_flagged_yet(sweep):
    proc, out, _, _ = sweep([pr_node(7, comments=[
        comment("review-claim", 40), comment("", 5, text="A or B?")])])
    assert "|QUESTION|" not in out, out


def test_a_protocol_act_after_the_question_answers_it(sweep):
    proc, out, _, _ = sweep([pr_node(7, comments=[
        comment("", 30, text="A or B?"),
        comment("finding", 20, text="1. Which caller reaches this?")])],
        status={"7": {"open": "88"}})
    assert "|QUESTION|" not in out, out


def test_untagged_prose_with_no_question_is_not_a_QUESTION(sweep):
    proc, out, _, _ = sweep([pr_node(7, comments=[
        comment("review-claim", 40), comment("", 20, text="Noted, carrying on.")])])
    assert "|QUESTION|" not in out, out


def test_the_question_limit_is_coordinator_config(sweep):
    proc, out, _, _ = sweep([pr_node(7, comments=[
        comment("review-claim", 40), comment("", 20, text="A or B?")])],
        env_extra={"AOS_TIMEOUT_QUESTION": "30"})
    assert "|QUESTION|" not in out, out


def test_a_question_never_masks_a_review_dispatch(sweep):
    proc, out, _, _ = sweep([pr_node(7, comments=[
        comment("", 20, text="A or B?")])])
    assert "PR|7|REVIEW|" in out, out


# --- the suites column reads the required checks only -----------------------

def _suites(out: str, n: int) -> str:
    row = next(ln for ln in out.splitlines() if ln.startswith(f"PR|{n}|"))
    return next(f for f in row.split("|") if f.startswith("suites=")).split("=", 1)[1]


REQUIRED_STATES = {
    "green": [run_ctx(n) for n in REQUIRED],
    "skipped": [run_ctx(n, "SKIPPED") for n in REQUIRED],
    "running": [run_ctx("suites"), run_ctx("runtime", None), run_ctx("sandbox")],
    "red": [run_ctx("suites", "FAILURE"), run_ctx("runtime"), run_ctx("sandbox")],
}


@pytest.mark.parametrize("mac", ["FAILURE", "CANCELLED", None, "SUCCESS", "SKIPPED"])
@pytest.mark.parametrize("required", sorted(REQUIRED_STATES))
def test_the_mac_check_never_moves_the_suites_column(sweep, required, mac):
    base = REQUIRED_STATES[required]
    _, without, _, _ = sweep([pr_node(7, labels=["ci-signoff"], checks=base)])
    _, with_mac, _, _ = sweep([pr_node(7, labels=["ci-signoff"],
                                       checks=base + [run_ctx("macos", mac, minutes=1)])])
    assert _suites(with_mac, 7) == _suites(without, 7), (without, with_mac)


def test_a_signed_off_pr_with_only_the_mac_check_red_is_not_RED(sweep):
    checks = [run_ctx(n) for n in REQUIRED] + [run_ctx("macos", "FAILURE")]
    _, out, _, _ = sweep([pr_node(7, labels=["ci-signoff"], checks=checks)])
    assert "|RED|" not in out and "suites=success" in out, out


def test_a_signed_off_pr_with_a_required_check_red_is_RED(sweep):
    _, out, _, _ = sweep([pr_node(7, labels=["ci-signoff"], checks=REQUIRED_STATES["red"])])
    assert "PR|7|RED|" in out and "suites=failure" in out, out


def test_a_later_skipped_entry_does_not_hide_a_required_red(sweep):
    checks = REQUIRED_STATES["red"] + [run_ctx("suites", "SKIPPED", minutes=1)]
    _, out, _, _ = sweep([pr_node(7, labels=["ci-signoff"], checks=checks)])
    assert "suites=failure" in out, out


def test_a_head_whose_only_check_is_the_mac_one_reads_none(sweep):
    _, out, _, _ = sweep([pr_node(7, labels=["ci-signoff"], checks=[run_ctx("macos", "FAILURE")])])
    assert _suites(out, 7) == "none", out


def test_skipped_entries_beside_a_green_run_read_green(sweep):
    checks = [run_ctx(n, minutes=5) for n in REQUIRED] + [run_ctx(n, "SKIPPED", minutes=1) for n in REQUIRED]
    _, out, _, _ = sweep([pr_node(7, labels=["ci-signoff"], checks=checks)])
    assert _suites(out, 7) == "success", out


def test_a_newer_success_beats_an_older_failure_of_one_required_name(sweep):
    checks = [run_ctx("suites", "FAILURE", minutes=30), run_ctx("suites", "SUCCESS", minutes=5),
              run_ctx("runtime"), run_ctx("sandbox")]
    _, out, _, _ = sweep([pr_node(7, labels=["ci-signoff"], checks=checks)])
    assert _suites(out, 7) == "success" and "|RED|" not in out, out


def test_a_newer_failure_beats_an_older_success_of_one_required_name(sweep):
    checks = [run_ctx("suites", "SUCCESS", minutes=30), run_ctx("suites", "FAILURE", minutes=5),
              run_ctx("runtime"), run_ctx("sandbox")]
    _, out, _, _ = sweep([pr_node(7, labels=["ci-signoff"], checks=checks)])
    assert _suites(out, 7) == "failure", out


def test_a_queued_rerun_with_no_start_time_is_unknown_not_the_older_failure(sweep):
    queued = dict(run_ctx("suites", None), startedAt=None)
    checks = [run_ctx("suites", "FAILURE", minutes=30), queued,
              run_ctx("runtime"), run_ctx("sandbox")]
    _, out, _, _ = sweep([pr_node(7, labels=["ci-signoff"], checks=checks)])
    assert _suites(out, 7) == "unknown" and "|RED|" not in out, out


def test_a_lone_run_with_no_start_time_still_reads_its_own_state(sweep):
    queued = dict(run_ctx("suites", None), startedAt=None)
    _, out, _, _ = sweep([pr_node(7, checks=[queued, run_ctx("runtime"), run_ctx("sandbox")])])
    assert _suites(out, 7) == "pending", out


def test_a_context_list_shorter_than_its_total_reads_unknown(sweep):
    _, out, _, _ = sweep([pr_node(7, labels=["ci-signoff"], total=101)])
    assert _suites(out, 7) == "unknown" and "|RED|" not in out, out


def test_a_rollup_that_reports_no_total_reads_unknown(sweep):
    node = pr_node(7)
    del node["commits"]["nodes"][0]["commit"]["statusCheckRollup"]["contexts"]["totalCount"]
    _, out, _, _ = sweep([node])
    assert _suites(out, 7) == "unknown", out


def test_the_query_reads_the_context_total():
    assert "contexts(first:100){totalCount" in SCRIPT.read_text()


def test_label_keeps_only_that_lanes_prs(sweep):
    proc, out, _, _ = sweep([pr_node(7, labels=["lane:a"]), pr_node(8, labels=["lane:b"]), pr_node(9)],
                            args=("--label", "lane:a"))
    assert proc.returncode == 0, proc.stderr
    assert [ln.split("|")[1] for ln in out.splitlines()] == ["7"], out


def test_pr_keeps_only_the_named_prs_and_ands_with_label(sweep):
    nodes = [pr_node(7, labels=["lane:a"]), pr_node(8, labels=["lane:a"]), pr_node(9)]
    proc, out, _, _ = sweep(nodes, args=("--pr", "7", "--pr", "9"))
    assert proc.returncode == 0, proc.stderr
    assert sorted(ln.split("|")[1] for ln in out.splitlines()) == ["7", "9"], out
    proc, out, _, _ = sweep(nodes, args=("--pr", "7", "--pr", "9", "--label", "lane:a"))
    assert [ln.split("|")[1] for ln in out.splitlines() if ln.startswith("PR|")] == ["7"], out
    assert "WATCH-ERROR pr-not-in-sweep:9" in out, out


def test_a_named_pr_the_sweep_cannot_see_is_an_error_not_silence(sweep):
    proc, out, _, _ = sweep([pr_node(7)], args=("--pr", "7", "--pr", "8"))
    assert [ln.split("|")[1] for ln in out.splitlines() if ln.startswith("PR|")] == ["7"], out
    assert "WATCH-ERROR pr-not-in-sweep:8" in out, out


def test_pr_needs_a_number(sweep):
    proc, out, _, _ = sweep([pr_node(7)], args=("--pr", "x"))
    assert proc.returncode == 2 and "WATCH-ERROR --pr-needs-a-number" in out


def test_a_held_pr_is_never_ready(sweep):
    proc, out, _, _ = sweep([pr_node(7, labels=["held"], comments=[comment("signoff", 5)])],
                            status={"7": {"ready": "yes"}})
    assert proc.returncode == 0, proc.stderr
    assert out.startswith("PR|7|HELD|"), out


def test_a_coordinator_ruling_after_the_split_request_clears_split_ask(sweep):
    ask = comment("split-request", 30, agent="impl")
    _, out, _, _ = sweep([pr_node(7, draft=True, comments=[ask])])
    assert out.startswith("PR|7|SPLIT-ASK|"), out
    other = comment("finding-ack", 20, agent="impl")
    _, out, _, _ = sweep([pr_node(7, draft=True, comments=[ask, other])])
    assert out.startswith("PR|7|SPLIT-ASK|"), out
    ruling = comment("finding", 20, agent="co", skill="pr-coordinator", text="Split ruled: accepted.")
    _, out, _, _ = sweep([pr_node(7, draft=True, comments=[ask, ruling])])
    assert out.startswith("PR|7|WIP|"), out


def nostart_node(created_min: int, commits: int = 1, changed: int = 0) -> dict:
    node = pr_node(7, draft=True)
    node.update(createdAt=ago(created_min), changedFiles=changed)
    node["commits"]["totalCount"] = commits
    return node


def test_a_draft_left_on_its_opener_commit_is_NOSTART(sweep):
    _, out, _, _ = sweep([nostart_node(46)])
    assert out.startswith("PR|7|NOSTART|"), out
    for young_or_started in (nostart_node(40), nostart_node(46, commits=2), nostart_node(46, changed=3)):
        _, out, _, _ = sweep([young_or_started])
        assert out.startswith("PR|7|WIP|"), out
    _, out, _, _ = sweep([nostart_node(20)], env_extra={"AOS_TIMEOUT_NOSTART": "15"})
    assert out.startswith("PR|7|NOSTART|"), out


DIRTY = "PRIMARY|DIRTY|/r|branch=main|files=1|matches=no|a.txt"


def test_a_dirty_primary_checkout_is_the_first_line(sweep):
    _, out, _, _ = sweep([pr_node(7)], env_extra={"FAKE_PRIMARY": DIRTY, "FAKE_PRIMARY_RC": "1"})
    assert out.splitlines()[0] == DIRTY
    assert out.splitlines()[1].startswith("PR|7|")


def test_a_clean_primary_checkout_adds_no_line(sweep):
    _, out, _, _ = sweep([pr_node(7)])
    assert [ln for ln in out.splitlines() if not ln.startswith("PR|")] == []


def test_a_failed_primary_read_is_a_watch_error_not_silence(sweep):
    _, out, _, _ = sweep([pr_node(7)], env_extra={"FAKE_PRIMARY": "PRIMARY|ERROR|boom", "FAKE_PRIMARY_RC": "2"})
    assert out.splitlines()[0] == "WATCH-ERROR primary-dirty-failed rc=2 PRIMARY|ERROR|boom"


def test_a_poll_prints_the_primary_line_once_then_clean_once(sweep):
    dirty = {"FAKE_PRIMARY": DIRTY, "FAKE_PRIMARY_RC": "1"}
    # three ticks in one run: the line prints on the first only (the in-run dedupe)
    proc, out, _, _ = sweep([pr_node(7)], env_extra=dirty, args=("--poll", "1"), ticks=3)
    assert proc.returncode == 0, proc.stderr
    assert out.splitlines().count(DIRTY) == 1
    # a second run on the same state file: still dirty, so no line
    _, out, _, _ = sweep([pr_node(7)], env_extra=dirty, args=("--poll", "1"), ticks=2)
    assert DIRTY not in out.splitlines()
    # clean again: PRIMARY|CLEAN once over two ticks
    _, out, _, _ = sweep([pr_node(7)], args=("--poll", "1"), ticks=2)
    assert out.splitlines().count("PRIMARY|CLEAN") == 1


def test_a_poll_runs_exactly_the_ticks_asked(sweep, tmp_path):
    ticks = tmp_path / "ticks.log"
    for n in (1, 3):
        ticks.write_text("")
        proc, _, _, _ = sweep([pr_node(7)], env_extra={"FAKE_PRIMARY_LOG": str(ticks)}, args=("--poll", "1"), ticks=n)
        assert proc.returncode == 0, proc.stderr
        assert ticks.read_text().splitlines() == ["tick"] * n
    proc, out, _, _ = sweep([pr_node(7)], env_extra={"AOS_SWEEP_TICKS": "x"}, args=("--poll", "1"))
    assert (proc.returncode, out) == (2, "WATCH-ERROR AOS_SWEEP_TICKS-needs-a-number\n")


def test_a_gh_hint_on_stderr_is_not_parsed_as_the_graphql_answer(sweep):
    proc, out, _, _ = sweep(
        [pr_node(7, comments=[comment("review-claim", 20), comment("hold", 5)])],
        env_extra={"FAKE_GH_HINT": "1"})
    assert proc.returncode == 0, proc.stderr
    assert "WATCH-ERROR" not in out, out
    assert field(out, 7, "findings") == "none", out


@pytest.mark.parametrize("labels", [(), ("held",)])
def test_a_signed_off_pr_that_conflicts_is_CONFLICT_not_READY(sweep, labels):
    proc, out, _, _ = sweep([pr_node(7, labels=labels, mergeable="CONFLICTING", comments=[comment("signoff", 5)])],
                            status={"7": {"ready": "yes"}})
    assert proc.returncode == 0, proc.stderr
    assert out.startswith("PR|7|CONFLICT|"), out


def test_a_signoff_label_alone_that_conflicts_is_CONFLICT(sweep):
    proc, out, _, _ = sweep([pr_node(7, labels=["ci-signoff"], mergeable="CONFLICTING")])
    assert proc.returncode == 0, proc.stderr
    assert out.startswith("PR|7|CONFLICT|"), out


def test_an_unsigned_pr_that_conflicts_is_not_CONFLICT(sweep):
    proc, out, _, _ = sweep([pr_node(7, mergeable="CONFLICTING")])
    assert proc.returncode == 0, proc.stderr
    assert out.startswith("PR|7|REVIEW|"), out


def test_a_signed_off_pr_github_has_not_computed_yet_stays_READY(sweep):
    proc, out, _, _ = sweep([pr_node(7, mergeable="UNKNOWN", comments=[comment("signoff", 5)])],
                            status={"7": {"ready": "yes"}})
    assert proc.returncode == 0, proc.stderr
    assert out.startswith("PR|7|READY|"), out


def test_the_query_reads_mergeable():
    assert "\n        mergeable\n" in SCRIPT.read_text()


def test_a_poll_ends_on_its_own_with_a_rearm_line_at_its_time_limit(sweep, tmp_path):
    ticks = tmp_path / "ticks.log"
    ticks.write_text("")
    proc, out, _, state = sweep([pr_node(7)], env_extra={"FAKE_PRIMARY_LOG": str(ticks)},
                                args=("--poll", "1", "--lifetime-m", "0"))
    assert proc.returncode == 0, proc.stderr
    assert out.splitlines()[-1] == f"WATCH-END|rearm|state={state}", out
    assert ticks.read_text().splitlines() == ["tick"]


def test_a_poll_inside_its_time_limit_prints_no_rearm_line(sweep):
    proc, out, _, _ = sweep([pr_node(7)], args=("--poll", "1", "--lifetime-m", "1"), ticks=2)
    assert proc.returncode == 0, proc.stderr
    assert "WATCH-END" not in out, out


@pytest.mark.parametrize("value", ["x", "", "12345"])
def test_lifetime_m_needs_whole_minutes_of_at_most_four_digits(sweep, value):
    proc, out, _, _ = sweep([pr_node(7)], args=("--poll", "1", "--lifetime-m", value), ticks=1)
    assert (proc.returncode, out) == (2, "WATCH-ERROR --lifetime-m-needs-minutes\n")


def test_a_leading_zero_lifetime_reads_as_decimal_minutes(sweep):
    proc, out, _, _ = sweep([pr_node(7)], args=("--poll", "1", "--lifetime-m", "08"), ticks=2)
    assert proc.returncode == 0, proc.stderr
    assert "WATCH-END" not in out, out
    assert proc.stderr == "", proc.stderr
    proc, out, _, state = sweep([pr_node(7)], args=("--poll", "1", "--lifetime-m", "00"))
    assert out.splitlines()[-1] == f"WATCH-END|rearm|state={state}", out


LINKS = "PRIMARY|NODE_MODULES|3 link(s) into a worktree|fix=relink the primary"


def test_both_primary_lines_come_before_the_pr_lines_and_print_once_per_change(sweep):
    # primary-dirty.sh prints DIRTY, then the AOS_PRIMARY_LINK_CHECK finding (#62).
    both = {"FAKE_PRIMARY": f"{DIRTY}\n{LINKS}", "FAKE_PRIMARY_RC": "1"}
    _, out, _, _ = sweep([pr_node(7)], env_extra=both)
    assert out.splitlines()[:2] == [DIRTY, LINKS] and out.splitlines()[2].startswith("PR|7|")
    proc, out, _, _ = sweep([pr_node(7)], env_extra=both, args=("--poll", "1"), ticks=2)
    assert proc.returncode == 0, proc.stderr
    assert out.splitlines().count(LINKS) == 1
    # the DIRTY line goes, the link finding stays: a change, so the remaining line prints again
    _, out, _, _ = sweep([pr_node(7)], env_extra={"FAKE_PRIMARY": LINKS, "FAKE_PRIMARY_RC": "1"}, args=("--poll", "1"), ticks=1)
    assert LINKS in out.splitlines() and "PRIMARY|CLEAN" not in out.splitlines()
