"""`pr-merge-land.sh`: which bring-forward refusals are a merge conflict, who
resolves one, and what happens when the reopen recording it fails to post."""
from __future__ import annotations

import pytest

from merge_land_harness import H0, H1, _result


def test_a_conflict_on_update_branch_reopens_and_stops(land):
    proc, out, calls, _ = land(update=[{"rc": 1, "out": "✗ Cannot update PR branch due to conflicts"}])
    assert proc.returncode == 1, out
    assert "textual conflict" in _result(out)
    tags = [c for c in calls if c.startswith("tag ")]
    assert len(tags) == 1 and " 7 reopen " in tags[0], calls
    assert "gh pr edit 7 --add-label ci-signoff" not in calls


@pytest.mark.parametrize(
    "raw",
    [
        "GraphQL: merge conflict between base and head (updatePullRequestBranch)",
        "GraphQL: Merge conflict between base and head (updatePullRequestBranch)",
    ],
    ids=["as-github-spells-it", "recapitalized"],
)
def test_the_unwrapped_graphql_conflict_is_a_refusal_too(land, raw):
    proc, out, calls, _ = land(update=[{"rc": 1, "out": raw}])
    assert proc.returncode == 1, out
    assert "textual conflict" in _result(out)
    tags = [c for c in calls if c.startswith("tag ")]
    assert len(tags) == 1 and " 7 reopen " in tags[0], calls
    assert calls.count("gh pr update-branch 7") == 1, "a refusal is not retried"


def test_a_bare_conflict_that_names_no_merge_conflict_is_never_a_reopen(land):
    err = {"rc": 1, "out": "HTTP 409: conflicting update in progress"}
    proc, out, calls, _ = land(update=[err, err])
    assert proc.returncode == 2, out
    assert "never a reopen" in _result(out)
    assert calls.count("gh pr update-branch 7") == 2, calls
    assert not [c for c in calls if c.startswith("tag ")], \
        "a raced write is not a merge conflict and must not null a signoff"


@pytest.mark.parametrize(
    "raw",
    [
        "No merge conflicts — HTTP 502 while updating the branch",
        "Merge conflict status unknown; try again later",
        "Run the following to resolve the merge conflicts locally:",
    ],
    ids=["negated", "status-unknown", "advice-line"],
)
def test_a_phrase_that_NEGATES_the_conflict_is_never_a_reopen(land, raw):
    err = {"rc": 1, "out": raw}
    proc, out, calls, _ = land(update=[err, err])
    assert proc.returncode == 2, out
    assert "never a reopen" in _result(out)
    assert calls.count("gh pr update-branch 7") == 2, calls
    assert not [c for c in calls if c.startswith("tag ")], \
        "a phrase that denies the conflict must not null a signoff"


def test_a_non_conflict_failure_is_retried_once_then_instrument_and_never_a_reopen(land):
    err = {"rc": 1, "out": "GraphQL: Something went wrong while executing your query."}
    proc, out, calls, _ = land(update=[err, err])
    assert proc.returncode == 2, out
    assert "never a reopen" in _result(out)
    assert calls.count("gh pr update-branch 7") == 2, calls
    assert not [c for c in calls if c.startswith("tag ")], "a 5xx must not null a signoff"


def test_a_transient_failure_then_success_carries_on(land):
    err = {"rc": 1, "out": "HTTP 502"}
    ok = {"rc": 0, "out": "✓ PR branch updated", "moves": H1}
    proc, out, calls, _ = land(update=[err, ok])
    assert proc.returncode == 0, out
    assert calls.count("gh pr update-branch 7") == 2


def test_a_conflict_whose_reopen_fails_to_post_still_stops_on_the_conflict(land):
    proc, out, _, _ = land(tag_rc=1, update=[{"rc": 1, "out": "✗ Cannot update PR branch due to conflicts"}])
    assert proc.returncode == 1, out
    assert "textual conflict" in _result(out) and "DID NOT POST" in _result(out)


# --- a conflict: the scope read names the paths, before any reopen ----------

CONFLICT = [{"rc": 1, "out": "✗ Cannot update PR branch due to conflicts"}]


def test_a_conflict_in_the_prs_own_files_reopens_naming_them(land):
    proc, out, calls, _ = land(update=CONFLICT, scope_out="RESULT: AUTHOR a.py b.py")
    assert proc.returncode == 1, out
    tags = [c for c in calls if c.startswith("tag ")]
    assert len(tags) == 1 and " 7 reopen " in tags[0] and "a.py b.py" in tags[0], calls
    assert "scope --scope " + H0 in " ".join(calls), calls


def test_the_conflict_scope_read_is_passed_the_prs_own_base(land):
    proc, out, calls, _ = land(update=CONFLICT, scope_out="RESULT: AUTHOR a.py", pr_base="trunk")
    assert proc.returncode == 1, out
    scopes = [c for c in calls if c.startswith("scope ")]
    assert len(scopes) == 1 and "--base origin/trunk" in scopes[0], calls


def test_a_scope_read_that_fails_is_instrument_not_a_reopen(land):
    proc, out, calls, _ = land(update=CONFLICT, scope_out="RESULT: INSTRUMENT — no git", scope_rc=2)
    assert proc.returncode == 2, out
    assert not [c for c in calls if c.startswith("tag ")], calls


def test_a_scope_answer_this_script_cannot_place_is_instrument(land):
    proc, out, calls, _ = land(update=CONFLICT, scope_out="RESULT: SOMETHING-ELSE")
    assert proc.returncode == 2, out
    assert not [c for c in calls if c.startswith("tag ")], calls


def test_gh_conflicting_but_local_scope_none_names_the_merge_route_not_instrument(land):
    proc, out, calls, _ = land(update=CONFLICT, scope_out="RESULT: NONE")
    assert proc.returncode == 1, out
    assert not [c for c in calls if c.startswith("tag ")], "not a reopen — the local merge is clean"
    res = _result(out)
    assert "GitHub's merge is not git's" in res and "resolution-verify" in res, res
