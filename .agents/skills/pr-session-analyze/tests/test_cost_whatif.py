"""cost_whatif reprices a digest's sessions under a model swap and compares efforts on PRs of one size."""

from __future__ import annotations

import importlib.util
import sys
from pathlib import Path

import pytest

SCRIPTS = Path(__file__).resolve().parents[1] / "scripts"
sys.path.insert(0, str(SCRIPTS))
_spec = importlib.util.spec_from_file_location("cost_whatif", SCRIPTS / "cost_whatif.py")
cw = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(cw)


def sess(role="pr-merger", model="claude-opus-5-5", effort="medium", ttl=None, turns=10, title="", desc="", **u):
    usage = {"input_tokens": 0, "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0, "output_tokens": 0}
    usage.update(u)
    return {"role": role, "models": {model: turns}, "efforts": {effort: turns}, "ttl": ttl or {}, "turns": turns,
            "usage": usage, "title": title, "description": desc}


def test_cost_prices_each_token_kind():
    s = sess(input_tokens=1_000_000, output_tokens=1_000_000, cache_read_input_tokens=1_000_000)
    assert cw.cost(s) == pytest.approx(4 + 20 + 0.2)


def test_cache_write_follows_the_ttl_split():
    s = sess(cache_creation_input_tokens=1_000_000, ttl={"5m": 1, "1h": 1})
    assert cw.cost(s) == pytest.approx(4 * (1.25 + 2) / 2)
    assert cw.cost(sess(cache_creation_input_tokens=1_000_000)) == pytest.approx(4 * 1.25)


def test_a_swap_reprices_the_same_tokens():
    s = sess(output_tokens=1_000_000)
    assert cw.cost(s, "sonnet-5-5") == pytest.approx(10)


def test_unknown_models_are_priced_as_the_default_and_named():
    unknown: set[str] = set()
    assert cw.model_key("claude-mystery-9", unknown) == cw.DEFAULT_MODEL
    assert unknown == {"claude-mystery-9"}


def test_price_override_parses():
    p = cw.parse_prices(["sonnet-5-5=3,15,0.3"])
    assert p["sonnet-5-5"] == (3.0, 15.0, 0.3)
    with pytest.raises(SystemExit):
        cw.parse_prices(["sonnet-5-5=3,15"])


def test_swap_arg_accepts_the_full_model_id():
    assert cw.parse_swap("pr-merger=claude-sonnet-5-5") == ("pr-merger", "sonnet-5-5", "")
    assert cw.parse_swap("pr-implementer=sonnet-5-5:medium") == ("pr-implementer", "sonnet-5-5", "medium")


def test_swap_counts_only_the_role_and_skips_sessions_already_on_the_target():
    rows = [sess(output_tokens=1_000_000), sess(role="pr-implementer", output_tokens=1_000_000),
            sess(model="claude-sonnet-5-5", output_tokens=1_000_000)]
    n, now, new = cw.swap(rows, "pr-merger", "sonnet-5-5")
    assert (n, now, new) == (1, pytest.approx(20), pytest.approx(10))


def test_swap_can_filter_by_effort():
    rows = [sess(effort="high", output_tokens=1_000_000), sess(effort="medium", output_tokens=1_000_000)]
    assert cw.swap(rows, "pr-merger", "sonnet-5-5", effort="high")[0] == 1


def test_rows_include_subagents():
    d = {"sessions": [dict(sess(), subagents=[sess(role="pr-review-subagent")])]}
    assert [r["role"] for r in cw.rows(d)] == ["pr-merger", "sub:pr-review-subagent"]


@pytest.mark.parametrize(("text", "pr"), [
    ("Implement PR 1669 (backup B6d-3)", 1669),
    ("pr-implementer: Implement PR #2201", 2201),
    ("Enumerate membership write paths", None),
])
def test_pr_number(text, pr):
    assert cw.pr_number(text) == pr


def test_a_fix_round_is_not_a_first_build():
    assert cw.is_first_build("Implement PR 12")
    assert not cw.is_first_build("Fix round 2 PR 1674")
    assert not cw.is_first_build("Resolve conflict on PR 9")


def test_numstat_skips_docs_binaries_and_excluded_paths():
    out = "10\t5\tsrc/a.ts\n3\t0\tsrc/a.unit.test.ts\n-\t-\tlogo.png\n50\t0\tREADME.md\n40\t0\tgen/generated/x.ts\n"
    assert cw.diff_lines(out, [r"/generated/"]) == 18


def test_matched_buckets_compare_turns_at_one_size():
    builds = [("medium", 40, 100), ("medium", 60, 200), ("high", 80, 150), ("medium", 100, 500)]
    table = cw.buckets(builds, [(20, 300), (300, 10**9)])
    assert table[0] == ((20, 300), {"medium": (2, 50, 150), "high": (1, 80, 150)})
    assert table[1][1] == {"medium": (1, 100, 500)}
