"""`pr-merge-land.sh` step 5: a red job in a run still in progress is waited on, then quoted."""
from __future__ import annotations

from merge_land_harness import H1, _status

RED = _status(head=H1, ci="suites FAILURE")
LOG = ("suites\tRun tests\t2026-10-01T10:00:00.1Z collected 9 items\n"
       "suites\tRun tests\t2026-10-01T10:00:09.2Z FAILED tests/gates/test_x.py::test_y - AssertionError: nope\n"
       "suites\tRun tests\t2026-10-01T10:00:09.3Z 1 failed, 8 passed\n")


def _tags(calls):
    return [c for c in calls if c.startswith("tag ") and " 7 reopen " in c]


def test_a_red_job_in_a_run_still_in_progress_is_waited_on_not_reopened(land):
    proc, out, calls, _ = land(
        status=[_status(), RED, RED, _status(head=H1, ci="SUCCESS")],
        unfinished=[1, 1, 0], failed_steps=["Run tests"])
    assert proc.returncode == 0, out
    assert not _tags(calls), calls
    assert "gh pr edit 7 --remove-label ci-signoff" not in calls


def test_a_red_in_a_completed_run_reopens_with_the_failing_line_quoted(land):
    proc, out, calls, _ = land(
        status=[_status(), RED, RED], unfinished=[1, 0], failed_steps=["Run tests"],
        log_failed=LOG)
    assert proc.returncode == 1, out
    tags = _tags(calls)
    assert len(tags) == 1, calls
    assert "FAILED tests/gates/test_x.py::test_y - AssertionError: nope" in tags[0], tags
    assert "collected 9 items" not in tags[0], tags
    assert "gh run view 123 --log-failed" in calls, calls


def test_a_red_in_a_run_that_never_completes_is_instrument_not_a_reopen(land):
    proc, out, calls, _ = land(status=[_status(), RED], unfinished=[1], failed_steps=["Run tests"])
    assert proc.returncode == 2, out
    assert not _tags(calls), calls


def test_a_completed_red_with_no_log_line_still_reopens(land):
    proc, out, calls, _ = land(status=[_status(), RED], log_failed="")
    assert proc.returncode == 1, out
    assert len(_tags(calls)) == 1, calls


def test_a_failing_line_is_quoted_from_a_log_far_past_the_pipe_buffer(land):
    # `head` exits on the first match while `sed` is still writing; under pipefail the
    # pipeline then reports SIGPIPE, which must not discard the line `head` printed.
    first = "suites\tRun tests\t2026-10-01T10:00:09.2Z FAILED tests/first.py::test_a - boom"
    many = "\n".join(
        f"suites\tRun tests\t2026-10-01T10:00:10.0Z FAILED tests/gates/test_{i}.py::test_y - AssertionError"
        for i in range(20000))
    proc, out, calls, _ = land(status=[_status(), RED, RED], failed_steps=["Run tests"],
                               log_failed=first + "\n" + many + "\n")
    assert proc.returncode == 1, out
    tags = _tags(calls)
    assert len(tags) == 1 and "FAILED tests/first.py::test_a - boom" in tags[0], tags


def test_a_broken_unfinished_read_is_instrument_never_a_reopen(land):
    proc, out, calls, _ = land(status=[_status(), RED], unfinished=["error"], failed_steps=["Run tests"],
                               log_failed=LOG)
    assert proc.returncode == 2, out
    assert not _tags(calls), calls
    assert "LANDED" not in out, out
