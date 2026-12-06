"""`pr-merge-land.sh`: the pr-merger skill's per-PR loop, one outcome per test."""
from __future__ import annotations

import os
import re
import select
import signal
import subprocess
import time
from pathlib import Path

import pytest

# `land` comes from conftest.py; the autouse fixture is this module's alone.
from merge_land_harness import (  # noqa: F401 — the autouse fixture re-registers here
    H0,
    H1,
    MAIN,
    SCRIPT,
    SKILL,
    VERIFY_DISJOINT,
    VERIFY_FAILED,
    _handoff_is_never_the_live_one,
    _result,
    _status,
)



def test_the_happy_path_lands_and_records_it(land):
    proc, out, calls, handoff = land()
    assert proc.returncode == 0, out
    assert _result(out).startswith("RESULT: LANDED"), out
    assert "closing issues closed" in _result(out)
    # The order the skill prescribes, and nothing local: status, update,
    # parents, verify, label, status again, merge, confirm.
    assert calls.index("status") < calls.index("gh pr update-branch 7") \
        < calls.index("verify 7 " + H1) < calls.index("gh pr edit 7 --add-label ci-signoff") \
        < calls.index("gh pr merge 7 --merge --match-head-commit " + H1), calls
    assert "gh pr edit 7 --remove-label ci-signoff" not in calls, \
        "a landed PR keeps the label: it is the record of the run that merged"
    assert not [c for c in calls if c.startswith("tag ")], "nothing to reopen on a clean landing"
    assert "RESULT: LANDED" in handoff.read_text()


def test_a_not_ready_answer_stops_before_touching_the_branch(land):
    proc, out, calls, _ = land(status=[_status(ready="no signoff tag absent")])
    assert proc.returncode == 1, out
    assert "aos-status refuses: signoff tag absent" in _result(out)
    assert "gh pr update-branch 7" not in calls


def test_a_broken_status_read_is_instrument_not_refusal(land):
    proc, out, calls, _ = land(status=[_status(rc=2)])
    assert proc.returncode == 2, out
    assert _result(out).startswith("RESULT: INSTRUMENT")
    assert "gh pr update-branch 7" not in calls


def test_untagged_notes_are_the_mergers_judgment_and_the_flag_says_it_was_made(land):
    notes = "1 untagged comment(s) since signoff — comment 9 by x: CI note"
    proc, out, calls, _ = land(status=[_status(notes=notes)])
    assert proc.returncode == 1, out
    assert "--notes-read" in _result(out)
    assert "gh pr update-branch 7" not in calls
    proc, out, _, _ = land("--notes-read", status=[_status(notes=notes), _status(head=H1, ci="SUCCESS")])
    assert proc.returncode == 0, out


def test_updated_but_the_head_never_moves_is_instrument_not_the_noop_arm(land):
    proc, out, calls, _ = land(update=[{"rc": 0, "out": "✓ PR branch updated"}])
    assert proc.returncode == 2, out
    assert "still reads" in _result(out)
    assert "verify 7 " + H0 not in calls, "the no-op arm was taken on an early read"


def test_already_up_to_date_is_the_noop_and_lands_on_the_signoff_head(land):
    proc, out, calls, _ = land(update=[{"rc": 0, "out": "✓ PR branch already up-to-date"}],
                               status=[_status(), _status(head=H0, ci="SUCCESS")])
    assert proc.returncode == 0, out
    assert "verify 7 " + H0 in calls


def test_a_merge_whose_first_parent_is_not_the_signoff_head_stops(land):
    proc, out, calls, _ = land(parents={H1: ["e" * 40, MAIN]})
    assert proc.returncode == 1, out
    assert "a push since signoff" in _result(out)
    assert "gh pr edit 7 --add-label ci-signoff" not in calls


def test_a_second_parent_off_main_stops(land):
    proc, out, _, _ = land(compare="diverged")
    assert proc.returncode == 1, out
    assert "second parent" in _result(out)


def test_verify_failed_stops(land):
    proc, out, calls, _ = land(verify_out=VERIFY_FAILED, verify_rc=1)
    assert proc.returncode == 1, out
    assert "gh pr edit 7 --add-label ci-signoff" not in calls


def test_the_disjoint_ok_row_after_the_bring_forward_is_a_collision_stop(land):
    proc, out, calls, _ = land(verify_out=VERIFY_DISJOINT, verify_rc=0)
    assert proc.returncode == 1, out
    assert "colliding" in _result(out)
    assert "gh pr edit 7 --add-label ci-signoff" not in calls


def test_ci_red_removes_the_label_reopens_with_the_head_and_stops(land):
    proc, out, calls, _ = land(status=[_status(), _status(head=H1, ci="sandbox FAILURE")])
    assert proc.returncode == 1, out
    assert "gh pr edit 7 --remove-label ci-signoff" in calls
    tags = [c for c in calls if c.startswith("tag ")]
    assert len(tags) == 1 and " 7 reopen " in tags[0] and "--head " + H1 in tags[0], calls
    assert "gh pr merge 7 --merge" not in calls


def test_a_run_that_never_appears_is_refired_once_then_instrument(land):
    proc, out, calls, _ = land(status=[_status()] + [_status(head=H1, ci="ABSENT")] * 9)
    assert proc.returncode == 2, out
    assert "re-firing" in _result(out) or "after re-firing" in _result(out), out
    assert calls.count("gh pr edit 7 --add-label ci-signoff") == 2, calls
    # Once for the re-fire, once on the way out: the batch is walking away from
    # this PR, and a label left behind bills a run on every later push.
    assert calls.count("gh pr edit 7 --remove-label ci-signoff") == 2, calls
    assert calls[-1] == "gh pr edit 7 --remove-label ci-signoff", calls
    assert not [c for c in calls if c.startswith("tag ")]


def test_a_run_that_never_appears_names_the_actions_delay_and_the_safe_recovery(land):
    proc, out, _, _ = land(status=[_status()] + [_status(head=H1, ci="ABSENT")] * 9)
    assert proc.returncode == 2, out
    assert "Actions delay" in _result(out) and "by hand and leave it on" in _result(out), out


def test_a_queued_run_newer_than_the_label_is_waited_for_not_refired(land):
    # #28: under an Actions delay the label's run exists but has no checks
    # yet. A re-fire would remove the label that run's jobs check.
    proc, out, calls, _ = land(status=[_status()] + [_status(head=H1, ci="ABSENT")] * 4
                               + [_status(head=H1, ci="SUCCESS")], arrived=[1])
    assert proc.returncode == 0, out
    assert calls.count("gh pr edit 7 --add-label ci-signoff") == 1, calls
    assert "gh pr edit 7 --remove-label ci-signoff" not in calls, calls
    assert "the event arrived" in out, out


def test_a_run_that_arrives_then_finishes_with_no_checks_still_refires_once(land):
    # The arrived run completed (all jobs skipped): no verdict, the wait resumes.
    proc, out, calls, _ = land(status=[_status()] + [_status(head=H1, ci="ABSENT")] * 2
                               + [_status(head=H1, ci="SUCCESS")], arrived=[1, 0])
    assert proc.returncode == 0, out
    assert calls.count("gh pr edit 7 --add-label ci-signoff") == 2, calls


def test_a_refired_label_that_then_runs_green_lands(land):
    proc, out, calls, _ = land(status=[_status(), _status(head=H1, ci="ABSENT"), _status(head=H1, ci="SUCCESS")])
    assert proc.returncode == 0, out
    assert calls.count("gh pr edit 7 --add-label ci-signoff") == 2


def test_a_status_note_is_printed_once_while_the_check_waits(land):
    note = "aos-status.sh: note: a check named 'typecheck + unit' exists\n"
    waiting = dict(_status(head=H1, ci="ABSENT"), stderr=note)
    proc, out, _, _ = land(status=[_status()] + [waiting] * 9)
    assert out.count("note: a check named 'typecheck + unit' exists") == 1, out


def test_a_zero_job_success_is_not_a_run(land):
    proc, out, calls, _ = land(status=[_status(), _status(head=H1, ci="SUCCESS", jobs="0")])
    assert proc.returncode == 1, out
    assert "zero-job" in _result(out)
    assert "gh pr merge 7 --merge" not in calls


def test_in_progress_is_waited_on_not_refused(land):
    proc, out, _, _ = land(status=[_status(), _status(head=H1, ci="suites IN_PROGRESS"),
                                   _status(head=H1, ci="SUCCESS")])
    assert proc.returncode == 0, out


def test_a_head_that_moves_during_the_wait_stops(land):
    proc, out, calls, _ = land(status=[_status(), _status(head="f" * 40, ci="ABSENT")])
    assert proc.returncode == 1, out
    assert "moved to" in _result(out)
    assert not [c for c in calls if c.startswith("gh pr merge")], calls
    assert "gh pr edit 7 --remove-label ci-signoff" in calls, \
        "the label bills a full run on every later push; an abandoned PR keeps none"


def test_a_merge_that_errored_but_landed_is_read_off_the_forge(land):
    proc, out, _, _ = land(merge_rc=1)
    assert proc.returncode == 0, out
    assert _result(out).startswith("RESULT: LANDED")


def test_a_merge_that_did_not_land_stops_with_the_forge_state(land):
    proc, out, _, _ = land(merge_rc=1, after={"state": "OPEN", "mergeCommit": None, "closingIssuesReferences": []})
    assert proc.returncode == 1, out
    assert "state=OPEN" in _result(out)


def test_an_unclosed_closing_issue_is_on_the_result_line(land):
    proc, out, _, _ = land(issues={"41": "OPEN"})
    assert proc.returncode == 0, out
    assert "WARN closing issue(s) not closed: #41=OPEN" in _result(out)


def test_a_closing_issue_that_closes_a_moment_later_is_no_warn(land):
    proc, out, calls, _ = land(issues={"41": ["OPEN", "CLOSED"]})
    assert proc.returncode == 0, out
    assert "closing issues closed" in _result(out) and "WARN" not in _result(out)
    assert sum(c.startswith("gh issue view 41 ") for c in calls) == 2


def test_a_closing_issue_still_open_after_every_read_warns(land):
    proc, out, calls, _ = land(issues={"41": ["OPEN"]})
    assert "WARN closing issue(s) not closed: #41=OPEN" in _result(out)
    assert sum(c.startswith("gh issue view 41 ") for c in calls) == 3


def test_usage_and_environment_are_exit_2_before_any_read(land, tmp_path):
    env = dict(os.environ)
    env.pop("AOS_AGENT", None)
    proc = subprocess.run([str(SCRIPT), "7"], capture_output=True, text=True, env=env)
    assert proc.returncode == 2
    assert "AOS_AGENT" in _result(proc.stdout)
    proc = subprocess.run([str(SCRIPT), "x"], capture_output=True, text=True,
                          env=dict(env, AOS_AGENT="a", AOS_SKILL="s"))
    assert proc.returncode == 2
    assert "usage" in _result(proc.stdout)


# --- pre-flight exits still keep the header's two promises -------------------
#
# `finish()`/`instrument()` are wired up before arg parsing, and HANDOFF
# resolves before TD's mktemp, so every pre-flight exit — mktemp included —
# still prints a RESULT: line and, when a handoff is resolvable, appends to
# it.

def test_a_failed_mktemp_is_instrument_with_a_result_line(land, tmp_path):
    # HANDOFF resolves before TD's mktemp — no TD dependency — so even this
    # earliest reachable failure still gets a real handoff append.
    no_such_dir = tmp_path / "does-not-exist"
    env = dict(os.environ, AOS_AGENT="a", AOS_SKILL="s", TMPDIR=str(no_such_dir),
               PR_MERGE_HANDOFF=str(tmp_path / "handoff.md"))
    proc = subprocess.run([str(SCRIPT), "7"], capture_output=True, text=True, env=env)
    assert proc.returncode == 2
    assert "mktemp failed" in _result(proc.stdout)
    assert "RESULT:" in (tmp_path / "handoff.md").read_text()


def test_an_unknown_flag_is_a_refusal_of_the_invocation_not_a_batch_outcome(land, tmp_path):
    handoff = tmp_path / "handoff.md"
    env = dict(os.environ, AOS_AGENT="a", AOS_SKILL="s", PR_MERGE_HANDOFF=str(handoff))
    proc = subprocess.run([str(SCRIPT), "7", "--nope"], capture_output=True, text=True, env=env)
    assert proc.returncode == 2
    assert "unknown flag" in _result(proc.stdout)
    assert "not appended to any batch handoff" in proc.stdout
    assert not handoff.exists(), handoff.read_text()


def test_an_unexpected_second_argument_is_a_refusal_of_the_invocation_too(land, tmp_path):
    handoff = tmp_path / "handoff.md"
    env = dict(os.environ, AOS_AGENT="a", AOS_SKILL="s", PR_MERGE_HANDOFF=str(handoff))
    proc = subprocess.run([str(SCRIPT), "7", "8"], capture_output=True, text=True, env=env)
    assert proc.returncode == 2
    assert "unexpected argument" in _result(proc.stdout)
    assert "not appended to any batch handoff" in proc.stdout
    assert not handoff.exists(), handoff.read_text()


def _minimal_path(tmp_path, *, omit, extra=()):
    """A PATH with just what pre-flight needs, `omit` left off it."""
    import shutil
    bindir = tmp_path / "minimal-bin"
    bindir.mkdir()
    for name in ("bash", "dirname", "git", "mktemp", "date", "mkdir", "gh", "jq", *extra):
        if name == omit:
            continue
        real = shutil.which(name)
        assert real, f"{name} not found on this machine's PATH"
        (bindir / name).symlink_to(real)
    return str(bindir)


def test_a_missing_gh_is_instrument_with_a_result_line(land, tmp_path):
    env = dict(os.environ, AOS_AGENT="a", AOS_SKILL="s",
               PATH=_minimal_path(tmp_path, omit="gh"),
               PR_MERGE_HANDOFF=str(tmp_path / "handoff.md"))
    proc = subprocess.run([str(SCRIPT), "7"], capture_output=True, text=True, env=env)
    assert proc.returncode == 2
    assert "gh not on PATH" in _result(proc.stdout)
    assert "RESULT:" in (tmp_path / "handoff.md").read_text()


def test_a_missing_jq_is_instrument_with_a_result_line(land, tmp_path):
    env = dict(os.environ, AOS_AGENT="a", AOS_SKILL="s",
               PATH=_minimal_path(tmp_path, omit="jq"),
               PR_MERGE_HANDOFF=str(tmp_path / "handoff.md"))
    proc = subprocess.run([str(SCRIPT), "7"], capture_output=True, text=True, env=env)
    assert proc.returncode == 2
    assert "jq not on PATH" in _result(proc.stdout)
    assert "RESULT:" in (tmp_path / "handoff.md").read_text()


# --- the label comes off whatever stopped the batch --------------------------

def test_every_stop_after_the_label_takes_the_label_back_off(land):
    proc, out, calls, _ = land(status=[_status(), _status(head=H1, ci="SUCCESS", jobs="0")])
    assert proc.returncode == 1, out
    assert "zero-job success" in _result(out)
    assert calls.count("gh pr edit 7 --remove-label ci-signoff") == 1, calls


# --- a reopen that did not post keeps the refusal it was recording -----------

def test_a_reopen_that_fails_to_post_still_names_the_red_and_says_it_is_owed(land):
    proc, out, calls, _ = land(tag_rc=1, status=[_status(), _status(head=H1, ci="suites FAILURE")])
    assert proc.returncode == 1, out
    assert "CI red on " + H1 in _result(out), out
    assert "DID NOT POST" in _result(out), out
    assert "gh pr edit 7 --remove-label ci-signoff" in calls


# --- a red whose failing step never ran a suite is rerun, not reopened -------

def test_a_setup_step_red_is_rerun_once_and_then_lands_on_the_green(land):
    proc, out, calls, _ = land(
        status=[_status(), _status(head=H1, ci="sandbox FAILURE"), _status(head=H1, ci="SUCCESS")],
        failed_steps=["Set up the sandbox runtime"])
    assert proc.returncode == 0, out
    assert "gh run rerun 123 --failed" in calls, calls
    assert not [c for c in calls if c.startswith("tag ")], "a setup red is not a verdict on the code"
    assert "gh pr edit 7 --remove-label ci-signoff" not in calls
    assert "gh pr merge 7 --merge --match-head-commit " + H1 in calls


def test_an_unnamed_uses_step_is_a_setup_red_despite_its_run_prefix(land):
    # The forge displays a `uses:` step with no `name:` as `Run <owner>/<action>@<ref>`.
    proc, out, calls, _ = land(
        status=[_status(), _status(head=H1, ci="suites FAILURE"), _status(head=H1, ci="SUCCESS")],
        failed_steps=["Run actions/checkout@v5"])
    assert proc.returncode == 0, out
    assert "gh run rerun 123 --failed" in calls, calls
    assert not [c for c in calls if c.startswith("tag ")], calls


def test_a_suite_step_red_is_still_a_reopen(land):
    proc, out, calls, _ = land(
        status=[_status(), _status(head=H1, ci="sandbox FAILURE")],
        failed_steps=["Run the sandbox rows"])
    assert proc.returncode == 1, out
    assert "gh run rerun" not in " ".join(calls), calls
    tags = [c for c in calls if c.startswith("tag ")]
    assert len(tags) == 1 and " 7 reopen " in tags[0], calls


def test_a_red_names_every_failed_step_not_only_the_check(land):
    proc, out, calls, _ = land(
        status=[_status(), _status(head=H1, ci="suites FAILURE")],
        failed_steps=["Run the runtime suite", "Check the CLI speed"])
    assert proc.returncode == 1, out
    assert "failed steps: Run the runtime suite; Check the CLI speed" in _result(out), out
    tags = [c for c in calls if c.startswith("tag ") and " 7 reopen " in c]
    assert tags and "Check the CLI speed" in tags[0], calls


def test_a_red_whose_failed_step_cannot_be_read_is_a_reopen(land):
    proc, out, calls, _ = land(
        status=[_status(), _status(head=H1, ci="sandbox FAILURE")], failed_steps=[])
    assert proc.returncode == 1, out
    assert "gh run rerun" not in " ".join(calls), calls
    assert [c for c in calls if c.startswith("tag ") and " 7 reopen " in c], calls


def test_a_second_red_after_the_rerun_is_a_reopen(land):
    proc, out, calls, _ = land(
        status=[_status(), _status(head=H1, ci="sandbox FAILURE"), _status(head=H1, ci="sandbox FAILURE")],
        failed_steps=["Set up the sandbox runtime"])
    assert proc.returncode == 1, out
    assert calls.count("gh run rerun 123 --failed") == 1, calls
    assert [c for c in calls if c.startswith("tag ") and " 7 reopen " in c], calls


# --- the merge names the head everything above it verified ------------------

def test_the_merge_pins_the_head_it_verified(land):
    proc, out, calls, _ = land()
    assert proc.returncode == 0, out
    assert "gh pr merge 7 --merge --match-head-commit " + H1 in calls, calls


def test_a_push_between_the_green_read_and_the_merge_is_refused_by_the_pin(land):
    proc, out, calls, _ = land(moves_before_merge="e" * 40,
                               after={"state": "OPEN", "mergeCommit": None, "closingIssuesReferences": []})
    assert proc.returncode == 1, out
    assert "state=OPEN" in _result(out), out


# --- re-entry after an interrupted batch ------------------------------------
#
# Every INSTRUMENT exit past step 2 leaves the PR on the bring-forward merge
# this script made, which aos-status refuses as `pushed since signoff`. Without
# a re-entry the PR can never be landed by the script again — and the prose
# path that used to cover it was deleted when the script was written.

RESUMING = ("no signoff head %s is not the current head — pushed since signoff "
            "(a bring-forward merge is the one exception: prove the parent shape, "
            "then re-read with --exempt-head)" % H0)


def test_the_bring_forward_refusal_names_resume_and_does_not_take_itself(land):
    proc, out, calls, _ = land(status=[_status(ready=RESUMING, head=H1)], head=H1)
    assert proc.returncode == 1, out
    assert "--resume" in _result(out), out
    assert "gh pr update-branch 7" not in calls
    assert not [c for c in calls if c.startswith("status --exempt-head")], \
        "the exemption is never taken without the flag"


def test_resume_proves_the_shape_before_the_predicate_is_asked_again(land):
    proc, out, calls, _ = land("--resume",
                               head=H1,
                               update=[{"rc": 0, "out": "✓ PR branch already up-to-date"}],
                               status=[_status(ready=RESUMING, head=H1),
                                       _status(head=H1),
                                       _status(head=H1, ci="SUCCESS")])
    assert proc.returncode == 0, out
    # The order is the whole safety property: the forge proves the shape, and
    # only then is the predicate asked with the head test moved.
    parents_read = next(i for i, c in enumerate(calls)
                        if c.startswith("gh api repos/acme/widgets/commits/" + H1))
    assert parents_read < calls.index("status --exempt-head " + H0), calls


def test_resume_cannot_launder_a_real_push(land):
    proc, out, calls, _ = land("--resume", head="e" * 40,
                               status=[_status(ready=RESUMING, head="e" * 40)])
    assert proc.returncode == 1, out
    assert "a push since signoff" in _result(out), out
    assert not [c for c in calls if c.startswith("status --exempt-head")], calls
    assert "gh pr update-branch 7" not in calls


def test_resume_still_refuses_on_every_arm_the_first_refusal_short_circuited(land):
    proc, out, calls, _ = land("--resume", head=H1,
                               status=[_status(ready=RESUMING, head=H1),
                                       _status(ready="no open findings 88", head=H1)])
    assert proc.returncode == 1, out
    assert "open findings 88" in _result(out), out
    assert "gh pr update-branch 7" not in calls


def test_resume_walks_back_through_a_second_bring_forward(land):
    H2 = "9" * 40
    proc, out, calls, _ = land("--resume", head=H1,
                               update=[{"rc": 0, "out": "✓ PR branch updated", "moves": H2}],
                               parents={H1: [H0, MAIN], H2: [H1, MAIN]},
                               status=[_status(ready=RESUMING, head=H1),
                                       _status(head=H1),
                                       _status(head=H2, ci="SUCCESS")])
    assert proc.returncode == 0, out
    assert "gh pr merge 7 --merge --match-head-commit " + H2 in calls, calls


def test_a_head_further_above_the_signoff_head_than_the_batch_ever_makes_stops(land):
    H2, H3 = "9" * 40, "8" * 40
    proc, out, _, _ = land("--resume", head=H3,
                           parents={H3: [H2, MAIN], H2: [H1, MAIN], H1: [H0, MAIN]},
                           status=[_status(ready=RESUMING, head=H3)])
    assert proc.returncode == 1, out
    assert "more than 2 merges above the signoff head" in _result(out), out


# --- every parse of an aos-status row fails closed ---------------------------
#
# Findings 1 and 2 of review comment 5504715033 were one defect wearing two
# faces: a READY value nobody enumerated fell out of the resume `case` and
# LANDED the PR, and a SIGNOFF row that plainly said "no signoff tag" was
# demanded as a sha by a guard above the READY branch and read as a broken
# instrument. The invariant these pin is one sentence: a status answer this
# script cannot place is never permission, and a refusal is never an
# instrument.

@pytest.mark.parametrize(
    "statuses,flags",
    [
        ([_status(ready="perhaps")], ()),
        ([_status(ready=RESUMING, head=H1), _status(ready="perhaps", head=H1),
          _status(head=H1, ci="SUCCESS")], ("--resume",)),
    ],
    ids=["first-read", "under-resume"],
)
def test_a_ready_row_this_script_cannot_place_is_never_permission(land, statuses, flags):
    proc, out, calls, _ = land(*flags, head=statuses[0]["head"],
                               update=[{"rc": 0, "out": "\u2713 PR branch already up-to-date"}],
                               status=statuses)
    assert proc.returncode == 2, out
    assert _result(out).startswith("RESULT: INSTRUMENT"), out
    assert "perhaps" in _result(out), out
    assert "gh pr update-branch 7" not in calls, calls
    assert "gh pr merge" not in " ".join(calls), calls


@pytest.mark.parametrize(
    "signoff_head",
    ["-", "none"],
    ids=["no-signoff-tag-at-all", "tag-carrying-no-head"],
)
def test_a_signoff_row_with_no_sha_is_the_refusal_it_states_not_a_broken_read(land, signoff_head):
    proc, out, calls, _ = land(status=[_status(ready="no signoff tag absent",
                                               signoff_head=signoff_head)])
    assert proc.returncode == 1, out
    assert "aos-status refuses: signoff tag absent" in _result(out), out
    assert "gh pr update-branch 7" not in calls


def test_a_missing_head_row_while_waiting_on_ci_is_instrument_not_a_push(land):
    proc, out, calls, _ = land(status=[_status(), _status(head=None, ci="SUCCESS")])
    assert proc.returncode == 2, out
    assert "no HEAD row" in _result(out), out
    assert "gh pr merge" not in " ".join(calls), calls
    assert "gh pr edit 7 --remove-label ci-signoff" in calls, \
        "the label still comes off on the way out"


# --- the bound is checked before the write that would breach it --------------

def test_at_the_bound_with_main_moved_the_bring_forward_is_not_run(land):
    H2, H3 = "9" * 40, "8" * 40
    proc, out, calls, _ = land("--resume", head=H2, compare="ahead",
                               update=[{"rc": 0, "out": "\u2713 PR branch updated", "moves": H3}],
                               parents={H3: [H2, MAIN], H2: [H1, MAIN], H1: [H0, MAIN]},
                               status=[_status(ready=RESUMING, head=H2),
                                       _status(head=H2),
                                       _status(head=H3, ci="SUCCESS")])
    assert proc.returncode == 1, out
    assert "gh pr update-branch 7" not in calls, \
        "the bound is checked BEFORE the write that would breach it"
    assert "PR_MERGE_MAX_HOPS" in _result(out), out


def test_at_the_bound_with_main_already_merged_the_pr_still_lands(land):
    H2 = "9" * 40
    proc, out, calls, _ = land("--resume", head=H2, compare="identical",
                               parents={H2: [H1, MAIN], H1: [H0, MAIN]},
                               update=[{"rc": 0, "out": "\u2713 PR branch already up-to-date"}],
                               status=[_status(ready=RESUMING, head=H2),
                                       _status(head=H2),
                                       _status(head=H2, ci="SUCCESS")])
    assert proc.returncode == 0, out
    assert "gh pr merge 7 --merge --match-head-commit " + H2 in calls, calls


# --- rows that are absent are broken reads, never quiet answers --------------

def test_a_missing_notes_row_is_instrument_not_a_demand_to_read_notes(land):
    proc, out, calls, _ = land(status=[_status(notes=None)])
    assert proc.returncode == 2, out
    assert "no NOTES row" in _result(out), out
    assert "gh pr update-branch 7" not in calls


# --- the instruments the script composes are checked before it starts --------

def test_a_verify_command_that_is_not_on_path_is_environment_not_a_failed_pr(land):
    proc, out, calls, handoff = land(verify_cmd="definitely-not-a-command verify-pr")
    assert proc.returncode == 2, out
    assert "not on PATH" in _result(out), out
    assert not calls, "nothing is read before the bench is checked"
    assert "RESULT:" in handoff.read_text(), "a pre-flight exit is still an outcome the handoff records"


@pytest.mark.parametrize("make", ["absent", "not executable"])
def test_a_gate_runner_that_cannot_run_is_environment_before_any_read(land, tmp_path, monkeypatch, make):
    runner = tmp_path / "no-such-runner"
    if make == "not executable":
        runner.write_text("#!/bin/sh\necho 'RESULT: OK'\n")
    monkeypatch.setenv("PR_MERGE_GATES", str(runner))
    proc, out, calls, handoff = land("--gate", "just test-gates")
    assert proc.returncode == 2, out
    assert str(runner) in _result(out) and "AOS_GATE_RUNNER" in _result(out), out
    assert not calls, "nothing is read before the bench is checked"
    assert "RESULT:" in handoff.read_text(), "a pre-flight exit is still an outcome the handoff records"


def _config_without_gate_runner(tmp_path, value=None):
    lines = [ln for ln in Path(os.environ["AOS_PR_SKILLS_ENV"]).read_text().splitlines()
             if not ln.startswith("AOS_GATE_RUNNER=")]
    if value is not None:
        lines.append(f'AOS_GATE_RUNNER="{value}"')
    config = tmp_path / "named.env"
    config.write_text("\n".join(lines) + "\n")
    return str(config)


@pytest.mark.parametrize("value", [None, ""])
def test_a_repo_with_no_gate_runner_lands_without_gates(land, tmp_path, monkeypatch, value):
    monkeypatch.setenv("AOS_PR_SKILLS_ENV", _config_without_gate_runner(tmp_path, value))
    proc, out, _, _ = land()
    assert proc.returncode == 0, out


@pytest.mark.parametrize("value", [None, ""])
def test_a_gate_with_no_runner_configured_is_environment_before_any_read(land, tmp_path, monkeypatch, value):
    monkeypatch.setenv("AOS_PR_SKILLS_ENV", _config_without_gate_runner(tmp_path, value))
    proc, out, calls, _ = land("--gate", "just test-gates")
    assert proc.returncode == 2, out
    assert "AOS_GATE_RUNNER is not set" in _result(out), out
    assert not calls, calls


def test_no_gate_flag_never_checks_the_runner(land, monkeypatch):
    monkeypatch.setenv("PR_MERGE_GATES", "/nonexistent/runner")
    proc, out, _, _ = land()
    assert proc.returncode == 0, out


def test_an_outcome_with_no_batch_handoff_says_so(land, tmp_path):
    lonely = tmp_path / "lonely"
    lonely.mkdir()
    link = lonely / "pr-merge-land.sh"
    link.symlink_to(SCRIPT)
    (lonely / "lib").symlink_to(SCRIPT.parent / "lib")
    subprocess.run(["git", "init", "-q", str(tmp_path)], check=True)
    proc, out, _, _ = land(script=link, handoff_env=False, cwd=str(tmp_path),
                           status=[_status(ready="no signoff tag absent")])
    assert proc.returncode == 1, out
    assert "in NO batch handoff" in out, out


def test_the_gate_runner_path_is_relative_to_the_repo_root(land, tmp_path, monkeypatch):
    lonely = tmp_path / "skills" / "pr-protocol" / "scripts"
    lonely.mkdir(parents=True)
    link = lonely / "pr-merge-land.sh"
    link.symlink_to(SCRIPT)
    (lonely / "lib").symlink_to(SCRIPT.parent / "lib")
    subprocess.run(["git", "init", "-q", str(tmp_path)], check=True)
    runner = tmp_path / "tools" / "gates"
    runner.parent.mkdir()
    runner.write_text('#!/usr/bin/env bash\necho "ran $*" > "$(dirname "$0")/ran"\necho "RESULT: OK"\n')
    runner.chmod(0o755)
    config = tmp_path / "named.env"
    config.write_text(re.sub(r'^AOS_GATE_RUNNER=".*"$', 'AOS_GATE_RUNNER="tools/gates"',
                             Path(os.environ["AOS_PR_SKILLS_ENV"]).read_text(), flags=re.M))
    monkeypatch.setenv("AOS_PR_SKILLS_ENV", str(config))
    proc, out, _, _ = land("--gate", "just test-gates", script=link, cwd=str(tmp_path))
    assert proc.returncode == 0, out
    assert (runner.parent / "ran").read_text().startswith("ran 7 "), out


# --- the label waits for the push's own run, and a cancellation is not a red -
#
# Measured at e6192c67 (the bring-forward the batch landed on): the commit at
# 13:34:30Z, `ci-signoff` at 13:34:38Z, the labeled event's run created
# 13:34:40Z and the push's own run created 13:34:42Z — the push event carries
# a payload snapshotted BEFORE the label, so its jobs skip, and being the
# newer run in `test-${{ github.ref }}` it cancels the labeled run that would
# have tested the head. Two runs, no job executed, and the checks read
# a cancellation. `jobs.total_count` was 2 on both, not 0.
#
# The forge's own conclusion, upcased by `check-run-verdicts.sh`. Spelled
# with two `l`s: the API's own value.
STOPPED = "suites CANCELLED"

def test_the_label_waits_for_the_pushs_own_run_to_exist(land):
    proc, out, calls, _ = land(runs=[0, 0, 1])
    assert proc.returncode == 0, out
    runreads = [i for i, c in enumerate(calls) if "/actions/runs?head_sha=" + H1 in c]
    assert len(runreads) >= 2, calls
    assert runreads[-1] < calls.index("gh pr edit 7 --add-label ci-signoff"), calls


def test_the_wait_for_the_pushs_run_is_bounded_and_labels_anyway(land):
    proc, out, calls, _ = land(runs=[0], push_run_wait="2")
    assert proc.returncode == 0, out
    assert "no run on " + H1 in out, out
    assert "gh pr edit 7 --add-label ci-signoff" in calls, calls


def test_a_head_that_did_not_move_waits_for_no_run(land):
    # `already up-to-date` pushed nothing, so no run will ever appear on the
    # head and the wait would burn its whole bound on every no-op landing.
    proc, out, calls, _ = land(update=[{"rc": 0, "out": "✓ PR branch already up-to-date"}],
                               status=[_status(), _status(head=H0, ci="SUCCESS")],
                               runs=[0])
    assert proc.returncode == 0, out
    assert not [c for c in calls if "/actions/runs?head_sha=" in c], calls


def test_a_stopped_run_refires_the_label_once_instead_of_reopening(land):
    proc, out, calls, _ = land(status=[_status(),
                                       _status(head=H1, ci=STOPPED, jobs="2"),
                                       _status(head=H1, ci="SUCCESS")])
    assert proc.returncode == 0, out
    assert not [c for c in calls if c.startswith("tag ")], \
        "a stopped run is not a verdict on the code and must not null a signoff"
    assert calls.count("gh pr edit 7 --add-label ci-signoff") == 2, calls
    # Remove, watch it go, add again: a re-add the forge processes before the
    # removal lands fires no `labeled` event at all.
    off = calls.index("gh pr edit 7 --remove-label ci-signoff")
    assert any("labels" in c for c in calls[off:]), calls


def test_a_second_cancellation_after_the_refire_is_an_instrument_stop(land):
    # The twin of a run that never appears: there is no verdict either way, so
    # there is nothing to reopen against. A reopen nulls a standing signoff,
    # and doing that over a run that returned no verdict is the damage the
    # wait above exists to prevent, arriving through the repair for it.
    proc, out, calls, _ = land(status=[_status()] + [_status(head=H1, ci=STOPPED, jobs="2")] * 9)
    assert proc.returncode == 2, out
    assert _result(out).startswith("RESULT: INSTRUMENT"), out
    assert H1 in _result(out), out
    assert not [c for c in calls if c.startswith("tag ")], calls
    assert calls.count("gh pr edit 7 --add-label ci-signoff") == 2, calls
    assert calls[-1] == "gh pr edit 7 --remove-label ci-signoff", calls


LOST_JOB = dict(ci="sandbox ABSENT", checks="suites=SUCCESS runtime=SUCCESS sandbox=ABSENT")


def test_a_run_that_lost_a_job_refires_the_label_once_instead_of_reopening(land):
    proc, out, calls, _ = land(status=[_status(), _status(head=H1, **LOST_JOB),
                                       _status(head=H1, ci="SUCCESS")])
    assert proc.returncode == 0, out
    assert not [c for c in calls if c.startswith("tag ")], calls
    assert calls.count("gh pr edit 7 --add-label ci-signoff") == 2, calls


def test_a_job_still_lost_after_the_refire_is_instrument_not_a_reopen(land):
    proc, out, calls, _ = land(status=[_status()] + [_status(head=H1, **LOST_JOB)] * 12)
    assert proc.returncode == 2, out
    assert _result(out).startswith("RESULT: INSTRUMENT"), out
    assert "sandbox ABSENT" in _result(out), out
    assert not [c for c in calls if c.startswith("tag ")], calls
    assert calls[-1] == "gh pr edit 7 --remove-label ci-signoff", calls


def test_a_red_beside_a_lost_job_is_still_a_reopen(land):
    lost = dict(ci="runtime ABSENT", checks="suites=SUCCESS runtime=ABSENT sandbox=FAILURE")
    proc, out, calls, _ = land(status=[_status(), _status(head=H1, **lost)])
    assert proc.returncode == 1, out
    assert "sandbox FAILURE" in _result(out), out
    tags = [c for c in calls if c.startswith("tag ")]
    assert len(tags) == 1 and " 7 reopen " in tags[0], calls


def test_a_lost_job_beside_one_still_running_is_waited_on(land):
    running = dict(ci="runtime ABSENT", checks="suites=SUCCESS runtime=ABSENT sandbox=IN_PROGRESS")
    proc, out, calls, _ = land(status=[_status(), _status(head=H1, **running),
                                       _status(head=H1, ci="SUCCESS")])
    assert proc.returncode == 0, out
    assert calls.count("gh pr edit 7 --add-label ci-signoff") == 1, calls


# --- no arm of this suite may write to a live fleet handoff -------------------
#
# `aos-workspace.sh fleet` resolves the PRIMARY checkout's `.aos/fleet/` from
# any cwd inside it, so a run with no PR_MERGE_HANDOFF appends a merger's
# outcome to production state. Two shapes are not outcomes at all: a `<pr>`
# that is not a number and a missing AOS_AGENT name neither a PR nor an agent.


@pytest.fixture
def stand_in_checkout(tmp_path):
    # A checkout aos-workspace.sh resolves, standing in for the live one.
    repo = tmp_path / "checkout"
    repo.mkdir()
    subprocess.run(["git", "init", "-q"], cwd=repo, check=True)
    return repo


def _fleet_lines(repo):
    fleet = repo / ".aos" / "fleet"
    if not fleet.is_dir():
        return []
    return [ln for f in sorted(fleet.glob("merge-batch-*.md"))
            for ln in f.read_text().splitlines()]


def _run_unhandoffed(repo, args, agent, skill="pr-merger", path=None):
    env = dict(os.environ, AOS_SKILL=skill)
    env.pop("PR_MERGE_HANDOFF", None)
    if skill is None:
        env.pop("AOS_SKILL", None)
    if agent is None:
        env.pop("AOS_AGENT", None)
    else:
        env["AOS_AGENT"] = agent
    if path is not None:
        env["PATH"] = path
    return subprocess.run([str(SCRIPT), *args], capture_output=True, text=True,
                          env=env, cwd=repo)


def test_a_real_outcome_still_reaches_the_resolved_fleet_handoff(stand_in_checkout, tmp_path):
    # The control is based on an exit whose classification nothing here is
    # arguing about: a missing `gh` is the environment, never the invocation.
    proc = _run_unhandoffed(stand_in_checkout, ["7"], "m-1[pr-merger|test:x]@h",
                            path=_minimal_path(tmp_path, omit="gh"))
    assert proc.returncode == 2
    assert "gh not on PATH" in _result(proc.stdout)
    assert [ln for ln in _fleet_lines(stand_in_checkout) if "gh not on PATH" in ln], \
        "the positive control: this workspace IS the one an unset handoff resolves"


def test_a_missing_skill_is_an_outcome_the_fleet_handoff_records(stand_in_checkout):
    proc = _run_unhandoffed(stand_in_checkout, ["7"], "m-1[pr-merger|test:x]@h", skill=None)
    assert proc.returncode == 2
    assert "AOS_SKILL is not set" in _result(proc.stdout)
    assert [ln for ln in _fleet_lines(stand_in_checkout) if "AOS_SKILL is not set" in ln], \
        "a named agent on a real PR attempted a batch — the handoff owns that outcome"


def test_an_unknown_flag_reaches_no_fleet_handoff_either(stand_in_checkout):
    proc = _run_unhandoffed(stand_in_checkout, ["7", "--nope"], "m-1[pr-merger|test:x]@h")
    assert proc.returncode == 2
    assert "unknown flag" in _result(proc.stdout)
    assert _fleet_lines(stand_in_checkout) == []


def test_a_missing_agent_is_in_no_batch_handoff(stand_in_checkout):
    proc = _run_unhandoffed(stand_in_checkout, ["7"], None)
    assert proc.returncode == 2
    assert "AOS_AGENT is not set" in _result(proc.stdout)
    assert _fleet_lines(stand_in_checkout) == []


def test_a_usage_refusal_is_in_no_batch_handoff(stand_in_checkout):
    proc = _run_unhandoffed(stand_in_checkout, ["x"], "a")
    assert proc.returncode == 2
    assert "usage" in _result(proc.stdout)
    assert _fleet_lines(stand_in_checkout) == []


def test_outside_t3_the_guard_never_runs(land):
    proc, out, calls, _ = land()
    assert proc.returncode == 0, out
    assert not [c for c in calls if c.startswith("t3 ")]


def test_a_guard_stop_stops_before_any_write(land):
    proc, out, calls, _ = land(t3=(1, "T3|pin|t-main\nGUARD|stop|T3 settles this thread on merge"))
    assert proc.returncode == 1, out
    assert "T3|pin|t-main" in out.splitlines()
    assert _result(out).startswith("RESULT: STOP"), out
    assert "t3 guard" in calls
    assert not [c for c in calls if c.startswith(("gh pr update-branch", "gh pr merge", "status"))]


def test_a_clear_guard_lands(land):
    proc, out, calls, _ = land(t3=(0, "GUARD|clear|T3 does not settle this project's threads on merge"))
    assert proc.returncode == 0, out
    assert "t3 guard" in calls


def test_a_guard_that_cannot_read_t3_is_instrument(land):
    proc, out, _, _ = land(t3=(2, ""))
    assert proc.returncode == 2, out
    assert "--settle-ok" in _result(out)


def test_settle_ok_skips_the_guard(land):
    proc, out, calls, _ = land("--settle-ok", t3=(1, "GUARD|stop|x"))
    assert proc.returncode == 0, out
    assert not [c for c in calls if c.startswith("t3 ")]


def test_a_landing_runs_the_reap_with_the_pr_number_and_notes_its_summary(land, tmp_path, monkeypatch):
    reap = tmp_path / "reap"
    reap.write_text(f"#!/bin/sh\necho \"reap $*\" >> {tmp_path}/reap.log\necho keep x\necho 'prune-worktrees: 2 trees pruned, 1 kept'\n")
    reap.chmod(0o755)
    monkeypatch.setenv("PR_MERGE_REAP", f"{reap} --pr")
    proc, out, _, _ = land()
    assert proc.returncode == 0 and _result(out).startswith("RESULT: LANDED"), out
    assert (tmp_path / "reap.log").read_text() == "reap --pr 7\n"
    assert "reap: prune-worktrees: 2 trees pruned, 1 kept" in out


def test_a_reap_failure_is_one_warn_note_and_the_landing_stands(land, tmp_path, monkeypatch):
    reap = tmp_path / "reap"
    reap.write_text("#!/bin/sh\necho boom >&2\nexit 3\n")
    reap.chmod(0o755)
    monkeypatch.setenv("PR_MERGE_REAP", str(reap))
    proc, out, _, _ = land()
    assert proc.returncode == 0 and _result(out).startswith("RESULT: LANDED"), out
    assert "WARN reap: exit 3: boom" in out


def test_a_reap_warn_shows_the_cause_not_the_just_wrapper_line(land, tmp_path, monkeypatch):
    # #42: a `just` recipe ends on its own error line; the cause comes before it.
    reap = tmp_path / "reap"
    reap.write_text("#!/bin/sh\necho pruning\necho 'fatal: cannot lock ref refs/remotes/origin/x' >&2\n"
                    "echo 'error: recipe `reap` failed on line 12 with exit code 128' >&2\nexit 128\n")
    reap.chmod(0o755)
    monkeypatch.setenv("PR_MERGE_REAP", str(reap))
    proc, out, _, _ = land()
    assert proc.returncode == 0 and _result(out).startswith("RESULT: LANDED"), out
    warn = next(line for line in out.splitlines() if "WARN reap" in line)
    assert "exit 128: pruning | fatal: cannot lock ref" in warn, out
    assert "error: recipe" not in warn, out


def test_a_hung_reap_ends_at_its_time_limit_and_result_still_prints(land, tmp_path, monkeypatch):
    # #3640: the reap blocks on a named pipe nobody writes (a hung `gh` or `git fetch`).
    fifo = tmp_path / "hang"
    os.mkfifo(fifo)
    reap = tmp_path / "reap"
    reap.write_text(f"#!/bin/sh\necho started\ncat {fifo}\n")
    reap.chmod(0o755)
    monkeypatch.setenv("PR_MERGE_REAP", str(reap))
    monkeypatch.setenv("PR_MERGE_REAP_TIMEOUT", "1")
    proc, out, _, _ = land()
    assert proc.returncode == 0 and _result(out).startswith("RESULT: LANDED"), out
    assert "WARN reap: no answer in 1s; ended it: started" in out


def test_a_hung_reap_loses_its_whole_process_group_at_the_time_limit(land, tmp_path, monkeypatch):
    # #3640 (N2): the limit ends the reap's children too, not only the reap. The reap starts a child that holds
    # the write end of the pipe `alive` and hangs. The child's death closes that end: the read side then sees EOF.
    fifo, alive, child = tmp_path / "hang", tmp_path / "alive", tmp_path / "child.pid"
    os.mkfifo(fifo)
    os.mkfifo(alive)
    rd = os.open(alive, os.O_RDONLY | os.O_NONBLOCK)  # a reader first: the child's open for writing does not block
    reap = tmp_path / "reap"
    reap.write_text(
        f"#!/bin/sh\nsh -c 'exec 3>{alive}; echo $$ > {child}; exec cat {fifo}' &\n"
        f"while [ ! -s {child} ]; do :; done\necho started\nwait\n"
    )
    reap.chmod(0o755)
    monkeypatch.setenv("PR_MERGE_REAP", str(reap))
    monkeypatch.setenv("PR_MERGE_REAP_TIMEOUT", "1")
    try:
        proc, out, _, _ = land()
        assert proc.returncode == 0 and _result(out).startswith("RESULT: LANDED"), out
        assert "WARN reap: no answer in 1s; ended it: started" in out
        ready, _, _ = select.select([rd], [], [], 10)
        assert ready and os.read(rd, 1) == b"", "the reap's child outlived the time limit"
    finally:
        os.close(rd)
        if child.exists():
            try:
                os.kill(int(child.read_text()), signal.SIGKILL)
            except (ProcessLookupError, ValueError):
                pass


def test_a_hung_reap_that_ignores_term_is_killed_after_the_grace(land, tmp_path, monkeypatch):
    reap = tmp_path / "reap"
    reap.write_text("#!/bin/sh\ntrap '' TERM\necho started\nsleep 30\n")
    reap.chmod(0o755)
    monkeypatch.setenv("PR_MERGE_REAP", str(reap))
    monkeypatch.setenv("PR_MERGE_REAP_TIMEOUT", "1")
    t0 = time.monotonic()
    proc, out, _, _ = land()
    assert proc.returncode == 0 and _result(out).startswith("RESULT: LANDED"), out
    assert "WARN reap: no answer in 1s; ended it: started" in out
    assert time.monotonic() - t0 < 20, "the reap outlived TERM"


def test_a_term_ignoring_child_dies_when_its_lead_exits_on_term(land, tmp_path, monkeypatch):
    alive, child = tmp_path / "alive", tmp_path / "child.pid"
    os.mkfifo(alive)
    rd = os.open(alive, os.O_RDONLY | os.O_NONBLOCK)
    reap = tmp_path / "reap"
    reap.write_text(
        f"#!/bin/sh\nsh -c 'trap \"\" TERM; exec 3>{alive}; echo $$ > {child}; exec sleep 30' &\n"
        f"while [ ! -s {child} ]; do :; done\necho started\nwait\n"
    )
    reap.chmod(0o755)
    monkeypatch.setenv("PR_MERGE_REAP", str(reap))
    monkeypatch.setenv("PR_MERGE_REAP_TIMEOUT", "1")
    try:
        proc, out, _, _ = land()
        assert proc.returncode == 0 and _result(out).startswith("RESULT: LANDED"), out
        ready, _, _ = select.select([rd], [], [], 10)
        assert ready and os.read(rd, 1) == b"", "the TERM-ignoring child outlived its lead"
    finally:
        os.close(rd)
        if child.exists():
            try:
                os.kill(int(child.read_text()), signal.SIGKILL)
            except (ProcessLookupError, ValueError):
                pass


def test_the_conftest_unsets_the_reap_env(land):
    assert "AOS_MERGE_REAP" not in os.environ and "PR_MERGE_REAP" not in os.environ


def test_a_stop_runs_no_reap(land, tmp_path, monkeypatch):
    reap = tmp_path / "reap"
    reap.write_text(f"#!/bin/sh\ntouch {tmp_path}/reaped\n")
    reap.chmod(0o755)
    monkeypatch.setenv("PR_MERGE_REAP", str(reap))
    proc, out, _, _ = land(status=[_status(ready="no signoff tag absent")])
    assert proc.returncode == 1, out
    assert not (tmp_path / "reaped").exists()
