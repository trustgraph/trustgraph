"""`pr-merge-land.sh`'s BASE: which branch the bring-forward ancestry compares
against — ALWAYS the PR's own declared base. No environment variable
selects it (round-2 finding 6: an override is the same silent wrong-base
bug with a new name)."""
from __future__ import annotations

from merge_land_harness import _result


def test_unset_base_compares_the_bring_forward_against_main(land):
    proc, out, calls, _ = land()
    assert proc.returncode == 0, out
    assert any(c.startswith("gh api ") and c.endswith("...main --jq .status") for c in calls), calls


def test_the_compare_target_is_always_derived_from_the_prs_own_base(land):
    # The mixed-batch case: the PR's own base is neither `main` nor any
    # batch's landing target — a stray hardcoded default (the old
    # `BASE="${BASE:-main}"`) would silently compare against the wrong
    # branch here instead of reading the fact off the PR.
    proc, out, calls, _ = land(pr_base="trunk")
    assert proc.returncode == 0, out
    assert any(c.startswith("gh api ") and c.endswith("...trunk --jq .status") for c in calls), calls
    assert not any(c.endswith("...main --jq .status") for c in calls), calls


def test_an_ambient_base_env_var_is_ignored(land):
    # A stale export from an earlier, differently-based batch (or the
    # `export BASE=feat/one-cli` round 1's SKILL.md told mergers to run)
    # must not win over the PR's own declared base.
    proc, out, calls, _ = land(base="feat/one-cli", pr_base="main")
    assert proc.returncode == 0, out
    assert any(c.startswith("gh api ") and c.endswith("...main --jq .status") for c in calls), calls
    assert not any(c.endswith("...feat/one-cli --jq .status") for c in calls), calls


def test_a_second_parent_off_the_prs_own_base_names_it_in_the_stop(land):
    proc, out, _, _ = land(pr_base="feat/one-cli", compare="diverged")
    assert proc.returncode == 1, out
    assert "is not on feat/one-cli" in _result(out), out
