"""`pr-merge-land.sh` step 6 reads the closing links first (#27): a retarget
can drop a stack top's `Closes #N`, and the merge is the last moment to
restore it."""
from __future__ import annotations

from merge_land_harness import H0, _result, _status

AS_IS = [_status()]
MERGE = f"gh pr merge 7 --merge --match-head-commit {H0}"
RESAVE = "gh pr edit 7 --body-file"


def _resaves(calls):
    return [c for c in calls if c.startswith(RESAVE)]


def test_linked_closing_issues_merge_with_no_resave(land):
    proc, out, calls, _ = land(as_is=True, status=AS_IS)
    assert proc.returncode == 0, out
    assert not _resaves(calls), calls
    assert calls.index(next(c for c in calls if "closingIssuesReferences" in c and "body" in c)) \
        < calls.index(MERGE), calls


def test_a_dropped_link_is_restored_by_one_resave_then_merges(land):
    proc, out, calls, _ = land(as_is=True, status=AS_IS, links=[[]], links_after_resave=[[41]])
    assert proc.returncode == 0, out
    assert len(_resaves(calls)) == 1, calls
    assert calls.index(_resaves(calls)[0]) < calls.index(MERGE), calls
    assert "after re-save" in out, out


def test_a_link_still_missing_after_the_resave_stops_with_nothing_merged(land):
    proc, out, calls, _ = land(as_is=True, status=AS_IS, links=[[]], links_after_resave=[[]])
    assert proc.returncode == 1, out
    assert _result(out).startswith("RESULT: STOP"), out
    assert "closing link(s) missing" in _result(out) and "#41" in _result(out), out
    assert not [c for c in calls if c.startswith("gh pr merge")], calls
    assert not [c for c in calls if c.startswith("tag ")], "a missing link is no verdict on the code: no reopen"


def test_one_missing_of_two_declared_is_still_missing(land):
    proc, out, calls, _ = land(as_is=True, status=AS_IS, body="Closes #41\nFixes #42",
                               links=[[41]], links_after_resave=[[41]])
    assert proc.returncode == 1, out
    assert "#42" in _result(out) and "#41" not in _result(out).split("missing")[1], out


def test_a_reference_in_a_code_span_is_not_declared(land):
    proc, out, calls, _ = land(as_is=True, status=AS_IS, body="Refs #41; not `Closes #9`", links=[[]])
    assert proc.returncode == 0, out
    assert not _resaves(calls), calls


def test_a_broken_link_read_is_instrument(land):
    proc, out, calls, _ = land(as_is=True, status=AS_IS, links=["error"])
    assert proc.returncode == 2, out
    assert _result(out).startswith("RESULT: INSTRUMENT"), out
    assert not [c for c in calls if c.startswith("gh pr merge")], calls


def test_the_bring_forward_path_checks_the_links_too(land):
    proc, out, calls, _ = land(links=[[]], links_after_resave=[[]])
    assert proc.returncode == 1, out
    assert "closing link(s) missing" in _result(out), out


def _fleet_base_next(tmp_path, monkeypatch):
    """A fleet whose AOS_BASE_BRANCH is `next` while the repo's default stays `main` (#119)."""
    from pathlib import Path
    fixture = Path(__file__).with_name("fixture.aos-pr-skills.env").read_text()
    env = tmp_path / "next.aos-pr-skills.env"
    env.write_text(fixture.replace('AOS_BASE_BRANCH="main"', 'AOS_BASE_BRANCH="next"'))
    monkeypatch.setenv("AOS_PR_SKILLS_ENV", str(env))


def test_a_pr_into_a_fleet_base_that_is_not_the_default_skips_the_link_check(land, tmp_path, monkeypatch):
    # GitHub links no closing issue on a PR into `next`; checking it as if it
    # were the default branch read every link as MISSING and stopped every merge.
    _fleet_base_next(tmp_path, monkeypatch)
    proc, out, calls, _ = land(as_is=True, status=AS_IS, pr_base="next", links=[[]], links_after_resave=[[]])
    assert proc.returncode == 0, out
    assert "SKIP base=next is not main" in out, out
    assert not _resaves(calls), calls
    assert MERGE in calls, calls


def test_a_pr_into_the_default_branch_is_checked_whatever_the_fleet_base(land, tmp_path, monkeypatch):
    _fleet_base_next(tmp_path, monkeypatch)
    proc, out, calls, _ = land(as_is=True, status=AS_IS, links=[[]], links_after_resave=[[]])
    assert proc.returncode == 1, out
    assert "closing link(s) missing" in _result(out), out


def test_an_unreadable_default_branch_is_instrument(land):
    proc, out, calls, _ = land(as_is=True, status=AS_IS, default_branch="")
    assert proc.returncode == 2, out
    assert _result(out).startswith("RESULT: INSTRUMENT"), out
    assert "default branch" in _result(out), out
    assert not [c for c in calls if c.startswith("gh pr merge")], calls
