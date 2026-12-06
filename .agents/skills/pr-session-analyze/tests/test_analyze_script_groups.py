"""The Bash-call tools count a call to a fleet script wherever the skills keep their scripts."""

from __future__ import annotations

import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))

import analyze_aos_calls  # noqa: E402
import analyze_bash_tools  # noqa: E402

CALLS = [
    "../pr-protocol/scripts/board.py show",
    ".agents/skills/pr-protocol/scripts/collision-matrix.sh 1 2",
    ".claude/skills/pr-merger/scripts/x.sh",
]


@pytest.mark.parametrize("call", CALLS)
def test_a_fleet_script_call_is_an_aos_script(call):
    assert analyze_bash_tools.classify(call) == "aos script (other)"
    assert analyze_aos_calls.FILTER.search(call)


def test_an_unrelated_script_is_not_one():
    assert analyze_bash_tools.classify("./scripts/deploy.sh") != "aos script (other)"
    assert not analyze_aos_calls.FILTER.search("./scripts/deploy.sh")


def test_the_verify_group_is_the_repos_verify_cmd(tmp_path, monkeypatch):
    import importlib

    cfg = tmp_path / "cfg.env"
    cfg.write_text('AOS_VERIFY_CMD="make verify"\n')
    monkeypatch.setenv("AOS_PR_SKILLS_ENV", str(cfg))
    mod = importlib.reload(analyze_bash_tools)
    try:
        assert mod.classify("make verify 12 abc") == "make verify"
        assert mod.classify("just verify-pr 12 abc") == "just (other)"
        cfg.write_text("# no verify\n")
        assert importlib.reload(analyze_bash_tools).VERIFY_CMD == ""  # no AOS_VERIFY_CMD: no verify group
    finally:
        monkeypatch.delenv("AOS_PR_SKILLS_ENV")
        importlib.reload(analyze_bash_tools)
