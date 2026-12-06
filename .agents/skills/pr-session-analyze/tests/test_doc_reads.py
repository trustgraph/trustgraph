"""doc_reads tells a whole-file read of a cited doc from a section read, and whose file it is."""

from __future__ import annotations

import importlib.util
import sys
from pathlib import Path

import pytest

SCRIPTS = Path(__file__).resolve().parents[1] / "scripts"
sys.path.insert(0, str(SCRIPTS))
_spec = importlib.util.spec_from_file_location("doc_reads", SCRIPTS / "doc_reads.py")
dr = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(dr)

F = ".agents/skills/pr-review-owner/SKILL.md"


@pytest.mark.parametrize(("tool", "inp", "kind"), [
    ("Read", {"file_path": "/w/" + F}, "whole"),
    ("Read", {"file_path": "/w/" + F, "offset": 40, "limit": 30}, "section"),
    ("Bash", {"command": f"cat {F}"}, "whole"),
    ("Bash", {"command": f"sed -n '/^## Stage 2/,/^## /p' {F}"}, "section"),
    ("Bash", {"command": f"sed -n 30,80p {F}"}, "section"),
    ("Bash", {"command": f"grep -n Cold {F}"}, "grep"),
    ("Bash", {"command": f"cd /w && cat docs/x.md; grep -n bar {F}"}, "grep"),
    ("Bash", {"command": f"cat {F} > /tmp/brief.md"}, "copy"),
])
def test_read_kind(tool, inp, kind):
    assert dr.read_kind(tool, inp, F) == kind


@pytest.mark.parametrize(("path", "doc"), [
    ("/home/u/.t3/worktrees/r/t3-1/.claude/skills/pr-merger/SKILL.md", ".agents/skills/pr-merger/SKILL.md"),
    ("/r/.agents/skills/pr-protocol/references/tags.md", ".agents/skills/pr-protocol/references/tags.md"),
    ("/r/docs/agents/testing.md", "docs/agents/testing.md"),
    ("/r/src/index.ts", None),
])
def test_docs_in(path, doc):
    assert dr.docs_in(path) == ({doc} if doc else set())


def test_own_files_are_the_roles_skill_and_the_protocol():
    assert dr.is_own("pr-review-owner", F)
    assert dr.is_own("sub:pr-review-subagent", ".agents/skills/pr-review-subagent/SKILL.md")
    assert dr.is_own("pr-merger", ".agents/skills/pr-protocol/SKILL.md")
    assert not dr.is_own("pr-coordinator", F)
    assert not dr.is_own("pr-coordinator", "docs/agents/testing.md")


def test_slices_that_cover_most_of_a_file_count_as_a_whole_read():
    assert dr.chunked_whole(section_tokens=850, file_tokens=1000)
    assert not dr.chunked_whole(section_tokens=300, file_tokens=1000)
    assert not dr.chunked_whole(section_tokens=300, file_tokens=0)
