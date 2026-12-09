"""Both channels, a negation that is not one, and a keyword shape that closes."""
from __future__ import annotations

import os
import subprocess
import sys
from pathlib import Path

import pytest

SKILL = Path(__file__).resolve().parents[1]
SCRIPT = SKILL / "scripts" / "check-closing-intent.sh"

FAKE_GH = f"#!{sys.executable}\n" + r'''import json, os, subprocess, sys

args = sys.argv[1:]

# Fail ONE read rather than all of them. A fake that dies on every call
# satisfies "a failed read is exit 2" from whichever guard happens to run
# first, so a mutation that removes one guard is never seen — measured: the
# first read's guard could be deleted with the suite still green.
_FAIL = os.environ.get("FAKE_GH_FAIL", "")
_FIELDS = args[args.index("--json") + 1] if "--json" in args else ""
if _FAIL and _FAIL in _FIELDS:
    sys.exit(1)


def answer(body):
    if "--jq" in args:
        filt = args[args.index("--jq") + 1]
        p = subprocess.run(["jq", "-r", filt], input=body,
                           capture_output=True, text=True)
        sys.stdout.write(p.stdout)
        sys.exit(p.returncode)
    sys.stdout.write(body)
    sys.exit(0)


closing_raw = os.environ.get("FAKE_GH_CLOSING", "")
# #1225: `closingIssuesReferences` reads empty for the first N reads of
# THIS field specifically — the body and refs reads are never affected, so
# the counter only advances on a `--json closingIssuesReferences` call.
if _FIELDS == "closingIssuesReferences":
    stale_calls = int(os.environ.get("FAKE_GH_CLOSING_STALE_CALLS", "0"))
    if stale_calls:
        counter = os.environ.get("FAKE_GH_CALL_COUNTER", "")
        n = int(open(counter).read()) if counter and os.path.exists(counter) else 0
        if n < stale_calls:
            closing_raw = ""
        if counter:
            open(counter, "w").write(str(n + 1))

# #129: the repo's default branch, read to decide whether the forge channel
# exists at all. FAKE_GH_DEFAULT="" serves an empty read.
if args[:2] == ["repo", "view"]:
    answer(json.dumps({"defaultBranchRef": {
        "name": os.environ.get("FAKE_GH_DEFAULT", "main")}}))

if args[:2] == ["pr", "view"]:
    answer(json.dumps({
        # The forge's OWN parse of the body, served independently of the body
        # text so a test can drive the #1045 shape: a reference the author
        # did not intend, from a sentence denying it.
        "closingIssuesReferences": [
            {"number": int(n)} for n in closing_raw.split() if n],
        "body": os.environ.get("FAKE_GH_BODY", ""),
        "headRefName": "feature",
        "baseRefName": os.environ.get("FAKE_GH_BASE", "main"),
    }))
sys.exit(0)
'''


@pytest.fixture
def harness(tmp_path):
    if not SCRIPT.is_file():
        pytest.skip("script not present")
    bindir = tmp_path / "bin"
    bindir.mkdir()
    gh = bindir / "gh"
    gh.write_text(FAKE_GH)
    gh.chmod(0o755)

    origin = tmp_path / "origin.git"
    subprocess.run(["git", "init", "-q", "--bare", str(origin)], check=True)
    repo = tmp_path / "repo"
    repo.mkdir()

    def git(*a, **kw):
        return subprocess.run(["git", *a], cwd=repo, check=True,
                              capture_output=True, text=True, **kw)

    git("init", "-q", "-b", "main")
    git("config", "user.email", "t@t")
    git("config", "user.name", "t")
    (repo / "f").write_text("x")
    git("add", "f")
    git("commit", "-qm", "init")
    git("remote", "add", "origin", str(origin))
    git("push", "-q", "origin", "main")

    def run(*, commits=(), body="", closing="", expect=None, fail="",
            stale_calls=0, retry_sleep="0", base="main", default="main"):
        git("checkout", "-q", "-B", "feature", "main")
        for i, msg in enumerate(commits):
            (repo / f"c{i}").write_text("y")
            git("add", f"c{i}")
            git("commit", "-qm", msg)
        if base != "main":
            git("push", "-q", "-f", "origin", f"main:{base}")
        git("push", "-q", "-f", "origin", "feature")
        git("checkout", "-q", "main")

        env = dict(os.environ,
                   PATH=f"{bindir}{os.pathsep}{os.environ['PATH']}",
                   FAKE_GH_BODY=body, FAKE_GH_CLOSING=closing,
                   FAKE_GH_CLOSING_STALE_CALLS=str(stale_calls),
                   FAKE_GH_CALL_COUNTER=str(tmp_path / "gh-closing.count"),
                   CHECK_CLOSING_RETRY_SLEEP=retry_sleep,
                   FAKE_GH_BASE=base, FAKE_GH_DEFAULT=default)
        if fail:
            env["FAKE_GH_FAIL"] = fail
        else:
            env.pop("FAKE_GH_FAIL", None)
        argv = [str(SCRIPT), "406"]
        if expect is not None:
            argv += ["--expect", expect]
        return subprocess.run(argv, cwd=str(repo), env=env,
                              capture_output=True, text=True)

    return run


# ── the ordinary PR ─────────────────────────────────────────────────────────

def test_agreeing_channels_pass(harness):
    r = harness(body="Closes #406", closing="406", commits=("a plain subject",))
    assert r.returncode == 0, (r.stdout, r.stderr)
    assert "RESULT: OK" in r.stdout
    assert "closes 406" in r.stdout


def test_a_pr_that_closes_nothing_passes_and_says_so(harness):
    r = harness(body="Refs #406", closing="", commits=("a plain subject",))
    assert r.returncode == 0, (r.stdout, r.stderr)
    assert "closes nothing" in r.stdout, r.stdout


# ── #747: the commit channel closes past the body ───────────────────────────

def test_a_commit_trailer_the_body_never_declared_fails(harness):
    r = harness(body="Refs #710", closing="", commits=("fix a thing\n\nCloses #710",))
    assert r.returncode == 1, (r.stdout, r.stderr)
    assert "MISMATCH" in r.stdout, r.stdout
    assert "710" in r.stdout


def test_a_trailer_the_body_DOES_declare_passes(harness):
    r = harness(body="Closes #710", closing="710",
                commits=("fix a thing\n\nCloses #710",))
    assert r.returncode == 0, (r.stdout, r.stderr)


# ── #1045: negation is not parsed ───────────────────────────────────────────

@pytest.mark.parametrize("line", [
    "Nothing here closes #985 — items remain on the track.",
    "This does not close #985.",
    "This PR doesn't close #985; items remain.",
    "This won't close #985, more PRs to come.",
    "Cannot close #985 in this PR.",
])
def test_a_negated_keyword_is_reported_as_a_HIT(harness, line):
    r = harness(body=f"Refs #985\n\n{line}", closing="985",
                commits=("a plain subject",))
    assert "NOTE" in r.stdout, (line, r.stdout)
    assert "985" in r.stdout, (line, r.stdout)


def test_the_denial_row_does_not_set_the_exit_code(harness):
    r = harness(body="Refs #985\n\nNothing here closes #985.", closing="985",
                commits=("a plain subject",))
    assert "NOTE" in r.stdout, r.stdout
    assert r.returncode == 0, (r.returncode, r.stdout)

    r2 = harness(body="Refs #985\n\nNothing here closes #985.", closing="985",
                 commits=("a plain subject",), expect="")
    assert r2.returncode == 1, (r2.returncode, r2.stdout)
    assert "EXPECTED" in r2.stdout, r2.stdout


def test_the_denial_row_quotes_the_line(harness):
    r = harness(body="Nothing here closes #985 — items remain on the track.",
                closing="985")
    assert "NOTE" in r.stdout, r.stdout
    section = r.stdout.split("NOTE", 1)[1]
    assert "Nothing here closes #985" in section, section


@pytest.mark.parametrize("line", [
    # DRAWN FROM REAL MERGED BODIES, not invented. A synthetic control cannot
    # fail this way, which is exactly why the first one did not: its fixture
    # carried no negation token at all, so it could not tell "the row is
    # correctly scoped" from "I happened not to use one of its words". An
    # assertion satisfied by something other than what its name claims —
    # raised on #1079 by planting the first line below into it.
    "Closes #1054. One docstring paragraph in `test_doctor.py`, no behavior change.",
    "`Closes #878` and `Closes #947`. No commit on this branch names #932 with a",
    "closing-keyword grep prints nothing, so this body's `Closes #864` is the only",
])
def test_an_ordinary_closes_line_is_not_read_as_a_denial(harness, line):
    r = harness(body=line, closing="406")
    assert "NOTE" not in r.stdout, (line, r.stdout)


# ── #1041: the separator is punctuation ─────────────────────────────────────

@pytest.mark.parametrize("subject", [
    "fixes  #123",
    "Closes #123",
    "resolves #123",
    "FIXED #123",
])
def test_every_closing_shape_the_forge_parses_is_seen(harness, subject):
    r = harness(body="Refs #123", closing="", commits=(subject,))
    assert r.returncode == 1, (subject, r.stdout)
    assert "123" in r.stdout, (subject, r.stdout)


@pytest.mark.parametrize("subject", [
    "Refs #123",
    "rename prefix#123 in the parser",
    "affixes #123 to the header",
    # MEASURED, not assumed. The forge does not act on this shape.
    # #986 is OPEN with closedAt null and ZERO `closed` timeline events
    # though `fix(#986):` reached main as one commit, 2f46e224 — the other
    # `(#986)` subjects are `refactor(`/`docs(` and carry no keyword;
    # #975's single `closed`
    # event has commit_id null, from a human 2h33m after the last of five
    # `fix(#975):` commits; and the control `Closes #710` DID close with
    # commit_id attribution through the same path. Raised on #1079.
    "fix(#123): a scoped subject",
    # The one shape left in the script's STILL UNMEASURED list after #1205
    # emptied the other two out of it. `owner/repo#N` puts a `/` and a word
    # between the keyword and the `#`, and the pattern wants only `:? *`.
    "closes owner/repo#123",
])
def test_a_shape_the_forge_does_not_parse_is_not_invented(harness, subject):
    r = harness(body="Refs #123", closing="", commits=(subject,))
    assert r.returncode == 0, (subject, r.stdout, r.stderr)
    assert "closes nothing" in r.stdout, (subject, r.stdout)


# ── #1180: the separator is punctuation, and a colon closes ─────────────────

@pytest.mark.parametrize("line", ["fixed: #406", "fix: #406", "Closes: #406"])
def test_the_colon_form_is_read_as_a_closing_keyword_in_a_BODY(harness, line):
    r = harness(body=line, closing="", commits=("a plain subject",))
    assert "body      406" in r.stdout, (line, r.stdout)


def test_the_colon_form_can_be_negated_like_any_other(harness):
    r = harness(body="Nothing here fixes: #406.", closing="406",
                commits=("a plain subject",))
    assert "NOTE" in r.stdout, r.stdout


@pytest.mark.parametrize("subject", ["fix: #123", "fixed:#123"])
def test_the_colon_form_in_a_COMMIT_is_counted(harness, subject):
    r = harness(body="Refs #123", closing="", commits=(subject,))
    assert r.returncode == 1, (subject, r.stdout)
    assert "123" in r.stdout, (subject, r.stdout)


@pytest.mark.parametrize("subject,why", [
    ("closes#123", "the separator is `:? *` — zero or more spaces, so none is fine"),
    ("bug-fix #123", "`-` is a word boundary, so the leading `\\b` admits `fix`"),
])
def test_the_two_shapes_the_comment_used_to_call_unmatched_are_counted(harness, subject, why):
    r = harness(body="Refs #123", closing="", commits=(subject,))
    assert r.returncode == 1, (subject, why, r.stdout)
    assert "123" in r.stdout, (subject, why, r.stdout)


# ── the caller's declared expectation ───────────────────────────────────────

def test_expect_matching_the_closing_set_passes(harness):
    r = harness(body="Closes #406", closing="406", expect="406")
    assert r.returncode == 0, (r.stdout, r.stderr)


def test_expect_missing_an_issue_that_will_close_fails(harness):
    r = harness(body="Closes #406\nCloses #407", closing="406 407",
                expect="406")
    assert r.returncode == 1, (r.stdout, r.stderr)
    assert "EXPECTED" in r.stdout, r.stdout


# ── the instrument itself ───────────────────────────────────────────────────

@pytest.mark.parametrize("which,names", [
    ("closingIssuesReferences", "cannot read PR"),
    ("body", "body"),
    ("headRefName", "refs"),
])
def test_a_FAILED_read_is_exit_2_not_a_clean_answer(harness, which, names):
    r = harness(body="Closes #406", closing="406", fail=which)
    assert r.returncode == 2, (which, r.returncode, r.stdout, r.stderr)
    assert "RESULT: OK" not in r.stdout, (which, r.stdout)
    # AND THE MESSAGE MUST NAME THE READ THAT FAILED. Exit 2 alone does not
    # distinguish which guard fired: with the refs guard deleted, exit 2 still
    # arrived from the downstream `git fetch`, so this parameter watched
    # nothing. Two of the three were covered, not three. Raised on #1079.
    assert names in r.stderr, (which, r.stderr)


def test_the_channel_difference_survives_numbers_of_different_widths(harness):
    # The commit set must be a PROPER SUBSET of the forge set, spanning both
    # widths. Two IDENTICAL lists do not reproduce it — `comm` suppresses
    # every common line and reports nothing however the lines are ordered,
    # which is how the first version of this test passed under the bug.
    r = harness(body="Closes #951\nCloses #952\nCloses #1043\nCloses #1047",
                closing="951 952 1043 1047",
                commits=("a subject\n\nCloses #1043",
                         "b subject\n\nCloses #1047"))
    assert "MISMATCH" not in r.stdout, r.stdout
    assert r.returncode == 0, (r.stdout, r.stderr)


def test_a_real_extra_is_still_caught_among_mixed_widths(harness):
    r = harness(body="Closes #951", closing="951",
                commits=("a subject\n\nCloses #951",
                         "b subject\n\nCloses #1043"))
    assert "MISMATCH" in r.stdout, r.stdout
    assert "1043" in r.stdout, r.stdout
    assert r.returncode == 1, (r.stdout, r.stderr)


def test_the_commit_channel_reaches_closes_and_expect(harness):
    # ASSERT THE ROWS THAT DIFFER, not the exit code. Both the correct script
    # and a forge-only one exit 1 here, because MISMATCH fires either way —
    # the first version of this test asserted the exit code and the mutation
    # sailed past it. What separates them is whether the number reaches the
    # `closes` row and satisfies `--expect`.
    r = harness(body="Refs #710", closing="", commits=("a subject\n\nCloses #710",),
                expect="710")
    closes = [l for l in r.stdout.splitlines() if l.strip().startswith("closes")]
    assert closes and closes[0].split()[1:] == ["710"], r.stdout
    assert "MISMATCH" in r.stdout, r.stdout          # the body never declared it
    assert "EXPECTED" not in r.stdout, (
        "the commit channel satisfies the expectation; an EXPECTED row here "
        "means `closes` was built from the forge alone")


@pytest.mark.parametrize("bad", ["#993", "993, 994", "993,994", "abc"])
def test_expect_rejects_a_token_that_is_not_a_bare_number(harness, bad):
    r = harness(body="Closes #406", closing="406", expect=bad)
    assert r.returncode == 2, (bad, r.returncode, r.stdout, r.stderr)
    assert "bare issue numbers" in r.stderr, (bad, r.stderr)


def test_a_reference_inside_a_code_span_is_not_a_denial(harness):
    r = harness(body="Deliberately **not** carrying `Closes #905` — it stays open.",
                closing="935")
    assert "NOTE" not in r.stdout, r.stdout
    assert r.returncode == 0, (r.returncode, r.stdout)


@pytest.mark.parametrize("line,why", [
    ("This does not apply here. Closes #985.", "the negation is in a PRECEDING clause"),
    ("No reviewer has raised anything that would stop this landing and it "
     "closes #985", "the negation is too far ahead in the same clause"),
])
def test_the_negation_bounds_are_load_bearing(harness, line, why):
    r = harness(body=line, closing="985")
    assert "NOTE" not in r.stdout, (why, r.stdout)


def test_a_backticked_keyword_in_a_COMMIT_message_is_still_counted(harness):
    r = harness(body="Refs #710", closing="",
                commits=("a subject\n\nquoting `Closes #710` while explaining it",))
    commits = [l for l in r.stdout.splitlines() if l.strip().startswith("commits")]
    assert commits and "710" in commits[0], r.stdout
    assert "MISMATCH" in r.stdout, r.stdout


# ── #1225: closingIssuesReferences lags a `gh pr create` ────────────────────

def test_a_stale_empty_forge_read_that_recovers_within_budget_passes_with_a_retry_said_out_loud(harness):
    r = harness(body="Closes #406", closing="406", commits=("a plain subject",),
                stale_calls=1)
    assert r.returncode == 0, (r.stdout, r.stderr)
    assert r.stdout.count("RETRY") == 1, r.stdout
    assert "RESULT: OK" in r.stdout, r.stdout


def test_a_forge_read_that_never_recovers_still_reports_the_mismatch(harness):
    r = harness(body="Closes #406", closing="406", commits=("a plain subject",),
                stale_calls=99)
    assert r.stdout.count("RETRY") == 3, r.stdout
    assert "forge     no closing reference" in r.stdout, r.stdout


def test_a_genuinely_empty_forge_read_pays_the_same_retries_and_still_reports_correctly(harness):
    # The script cannot tell a real "closes nothing" PR from the stale
    # window, so it retries here too — the deliberate cost this design
    # accepts rather than risk a false MISMATCH (see the retry's comment).
    r = harness(body="Refs #406", closing="", commits=("a plain subject",))
    assert r.stdout.count("RETRY") == 3, r.stdout
    assert r.returncode == 0, r.stdout
    assert "closes nothing" in r.stdout, r.stdout


def test_a_non_empty_forge_read_is_never_retried(harness):
    r = harness(body="Closes #406", closing="406", commits=("a plain subject",))
    assert "RETRY" not in r.stdout, r.stdout


# ── #129: off the default branch there is no forge channel ──────────────────
# GitHub fills `closingIssuesReferences` only on a PR into the repo's default
# branch. A fleet PR into `next` read `[]` there whatever its body said, and
# this check FAILed every one of them (#120, #127).

def test_a_pr_into_a_non_default_base_judges_on_the_body_not_the_empty_forge(harness):
    r = harness(body="Closes #406", closing="", commits=("a plain subject",),
                base="next", expect="406")
    assert r.returncode == 0, (r.stdout, r.stderr)
    assert "forge     n/a" in r.stdout, r.stdout
    assert "next is not the default branch main" in r.stdout, r.stdout
    assert "closes    406" in r.stdout, r.stdout
    assert "RETRY" not in r.stdout, r.stdout  # no forge read to wait on


def test_off_the_default_branch_a_commit_closing_past_the_body_still_fails(harness):
    r = harness(body="Closes #406", closing="", base="next",
                commits=("a subject\n\nCloses #710",))
    assert r.returncode == 1, (r.stdout, r.stderr)
    assert "MISMATCH" in r.stdout and "710" in r.stdout, r.stdout


def test_off_the_default_branch_expect_still_binds(harness):
    r = harness(body="Refs #406", closing="", base="next", expect="406")
    assert r.returncode == 1, (r.stdout, r.stderr)
    assert "EXPECTED" in r.stdout, r.stdout


def test_into_the_default_branch_a_missing_forge_link_still_fails(harness):
    # The fleet base differs from the default, but THIS PR targets the
    # default: the forge channel applies, retries, and its absence fails.
    r = harness(body="Closes #406", closing="", base="main", default="main",
                commits=("a subject\n\nCloses #406",), expect="406",
                stale_calls=99)
    assert r.stdout.count("RETRY") == 3, r.stdout
    assert "forge     no closing reference" in r.stdout, r.stdout
    assert r.returncode == 1, (r.stdout, r.stderr)


def test_a_failed_default_branch_read_is_exit_2(harness):
    r = harness(body="Closes #406", closing="406", fail="defaultBranchRef")
    assert r.returncode == 2, (r.stdout, r.stderr)
    assert "RESULT: OK" not in r.stdout, r.stdout
    assert "default branch" in r.stderr, r.stderr


def test_an_empty_default_branch_read_is_exit_2_not_a_guess(harness):
    r = harness(body="Closes #406", closing="", base="next", default="")
    assert r.returncode == 2, (r.stdout, r.stderr)
    assert "RESULT: OK" not in r.stdout, r.stdout
    assert "default branch" in r.stderr, r.stderr
