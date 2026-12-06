"""`aos-status.sh`'s VERDICT row: which word it reads out of a verdict comment."""
from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

import pytest

SKILL = Path(__file__).resolve().parents[1]
SCRIPT = SKILL / "scripts" / "aos-status.sh"

# The CI halves are not this module's subject; serving no check runs leaves
# them ABSENT, and the VERDICT row prints either way.
FAKE_GH = f"#!{sys.executable}\n" + r'''import json, os, sys
args = sys.argv[1:]
if args[:2] == ["repo", "view"]:
    sys.stdout.write("acme/widgets"); sys.exit(0)
if args[:2] == ["pr", "view"]:
    sys.stdout.write(json.dumps({
        "number": 7, "state": "OPEN",
        "headRefOid": os.environ.get("FAKE_HEAD", ""), "labels": [],
    })); sys.exit(0)
if args[:1] == ["api"]:
    if "/comments" in args[1]:
        for item in json.loads(os.environ.get("FAKE_COMMENTS", "[]")):
            sys.stdout.write(json.dumps(item) + "\n")
    sys.exit(0)
sys.exit(1)
'''

HEAD = "a" * 40
TAG = f"<!-- @aos action=verdict skill=s agent=ag-1[r|m:e]@h head={HEAD} -->"


@pytest.fixture
def verdict(tmp_path):
    if shutil.which("jq") is None:
        pytest.skip("jq is a hard dependency of the script under test")
    bindir = tmp_path / "bin"
    bindir.mkdir()
    (bindir / "gh").write_text(FAKE_GH)
    (bindir / "gh").chmod(0o755)

    def run(body):
        comment = {"id": 9, "created_at": "2026-01-01T09:00:00Z",
                   "body": f"{TAG}\n{body}", "user": {"login": "someone"}}
        env = dict(os.environ,
                   PATH=f"{bindir}{os.pathsep}{os.environ['PATH']}",
                   FAKE_HEAD=HEAD, FAKE_COMMENTS=json.dumps([comment]))
        proc = subprocess.run([str(SCRIPT), "7"], capture_output=True,
                              text=True, env=env)
        assert proc.returncode == 0, proc.stdout + proc.stderr
        rows = [ln for ln in proc.stdout.splitlines() if ln.startswith("VERDICT:")]
        assert len(rows) == 1, proc.stdout
        return rows[0].split()[1]
    return run


# --- the vocabulary, in the shapes reviewers write it ----------------------

def test_a_bare_verdict_word_is_read(verdict):
    assert verdict("**BLOCKS** — one finding.") == "BLOCKS"


def test_a_verdict_whose_bold_word_carries_a_period_is_still_read(verdict):
    assert verdict("**LGTM.** ContextVar bind/reset verified by command.") == "LGTM"


def test_a_qualifier_after_the_word_is_still_that_verdict(verdict):
    assert verdict("**BLOCKS on ITEM 3 ONLY** — and on its CLASS.") == "BLOCKS"


def test_non_blocking_is_not_read_as_blocks(verdict):
    assert verdict("**NON-BLOCKING on the docstring** — land it.") == "NON-BLOCKING"


# --- the unsafe direction #2139 measured ------------------------------------

def test_a_later_bold_word_never_supplies_the_verdict(verdict):
    assert verdict(
        "**BLOCKS on item 3 only** — one finding.\n\n**LGTM** once that lands."
    ) == "BLOCKS"


def test_a_body_whose_only_bold_words_are_receipts_reports_no_verdict(verdict):
    assert verdict(
        "I could not reach a verdict this round.\n\n"
        "**Runs:** just test-changed, green.\n**Budget:** 2 of 3 rounds spent."
    ) == "UNPARSED"


def test_an_opening_line_outside_the_vocabulary_is_a_refusal(verdict):
    assert verdict("**BLOCKSMITH** is not a verdict word.") == "UNPARSED"


def test_an_empty_body_reports_no_verdict(verdict):
    assert verdict("") == "UNPARSED"
