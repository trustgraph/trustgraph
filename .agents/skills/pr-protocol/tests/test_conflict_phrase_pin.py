"""The conflict-reopen phrase pr-sweep.sh's RESOLVED flag reads must be the
exact literal pr-merge-land.sh posts — pinned here so a reword of either
side alone goes red, per the reopen row in pr-protocol/SKILL.md.

The literal is `conflicts with main`, unchanged by base (round-2 finding
7): the emitter (this script, run from whichever base's worktree a batch
lands from) and the matcher (pr-sweep.sh, run from a coordinator's
checkout) run from independent trees by construction, and a posted comment
body is immutable, so the phrase is a wire token — it cannot vary per base
on one side without breaking the other. The real base travels in a
separate sentence the matcher never reads."""
from __future__ import annotations

from pathlib import Path

SKILL = Path(__file__).resolve().parents[1]
PHRASE = "conflicts with main"


def test_pr_merge_land_posts_the_pinned_phrase():
    text = (SKILL / "scripts" / "pr-merge-land.sh").read_text()
    assert f': this branch {PHRASE} in the PR\'s own files' in text, \
        "pr-merge-land.sh's reopen body no longer posts the pinned phrase"


def test_pr_sweep_reads_the_same_pinned_phrase():
    text = (SKILL / "scripts" / "pr-sweep.sh").read_text()
    assert f'test("{PHRASE}"; "i")' in text, \
        "pr-sweep.sh's RESOLVED flag no longer matches the pinned phrase"


def test_pr_protocol_quotes_the_same_pinned_phrase():
    text = (SKILL / "SKILL.md").read_text()
    assert f"`{PHRASE}`" in text, \
        "pr-protocol/SKILL.md's reopen row no longer quotes the pinned phrase"
