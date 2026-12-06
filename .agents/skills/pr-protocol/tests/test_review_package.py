"""`review-package.sh`: what a round is handed, and what it refuses to hand."""
from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

import pytest

SKILL = Path(__file__).resolve().parents[1]
SCRIPT = SKILL / "scripts" / "review-package.sh"

PR = "7"
PR_BF = "8"
PR_OCTOPUS = "9"
PR_OFF_MAIN = "10"
PR_RESIDUAL = "11"
PR_RESIDUAL_REVERSE = "12"
PR_MIXED = "13"
PR_EMPTY_AUTHORED = "14"
PR_RESOLVED = "15"
PR_NESTED_MAIN = "16"
PR_LANDED = "17"
PR_HAND_EDIT = "19"
PR_HAND_EDIT_THEIRS = "20"
PR_TWO_BF = "21"

GIT_ENV = {
    "GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@t.invalid",
    "GIT_COMMITTER_NAME": "t", "GIT_COMMITTER_EMAIL": "t@t.invalid",
    "GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1",
}


@pytest.fixture(scope="module")
def pr_repo(tmp_path_factory):
    """A clone whose `origin` carries main and one PR ref of three commits."""
    base = tmp_path_factory.mktemp("review-package")
    origin, work = base / "origin.git", base / "work"
    env = {**os.environ, **GIT_ENV}

    def git(*a, cwd=work):
        return subprocess.run(["git", *a], cwd=cwd, env=env,
                              capture_output=True, text=True, check=True).stdout.strip()

    subprocess.run(["git", "init", "-q", "--bare", "-b", "main", str(origin)],
                   env=env, check=True)
    work.mkdir()
    git("init", "-q", "-b", "main")
    (work / "base.txt").write_text("base\n")
    git("add", "-A"), git("commit", "-qm", "base")
    git("remote", "add", "origin", str(origin))
    git("push", "-q", "origin", "main")

    git("checkout", "-qb", "feature")
    heads = []
    for i in range(3):
        (work / f"f{i}.txt").write_text(f"{i}\n")
        git("add", "-A"), git("commit", "-qm", f"round {i}")
        heads.append(git("rev-parse", "HEAD"))
    git("push", "-q", "origin", f"HEAD:refs/pull/{PR}/head")

    # main moves on under the branch — the everyday way a caller's `--since`
    # lands on a sha the head does not descend from.
    git("checkout", "-q", "main")
    (work / "elsewhere.txt").write_text("elsewhere\n")
    git("add", "-A"), git("commit", "-qm", "main moved on")
    git("push", "-q", "origin", "main")
    git("fetch", "-q", "origin")
    return work, heads


@pytest.fixture(scope="module")
def bring_forward(pr_repo):
    """PR 8: a signed-off head, the merger's merge of main over it, then a fix."""
    work, heads = pr_repo
    env = {**os.environ, **GIT_ENV}

    def git(*a):
        return subprocess.run(["git", *a], cwd=work, env=env,
                              capture_output=True, text=True, check=True).stdout.strip()

    git("checkout", "-q", "-B", "bf", heads[-1])
    # The shape `gh pr update-branch` leaves: FIRST parent the signed-off
    # head, second parent a commit on main.
    git("merge", "-q", "--no-ff", "-m", "Merge branch 'main' into bf", "origin/main")
    merge = git("rev-parse", "HEAD")
    git("push", "-q", "origin", f"HEAD:refs/pull/{PR_BF}/head")
    (work / "fix.txt").write_text("the fix\n")
    git("add", "-A"), git("commit", "-qm", "the fix the reopen asked for")
    fix = git("rev-parse", "HEAD")
    git("push", "-q", "origin", f"HEAD:refs/pull/{PR_BF}/head")
    git("checkout", "-q", "feature")
    return work, heads[-1], merge, fix


@pytest.fixture(scope="module")
def hand_edit_whole(pr_repo):
    """PR 19: a bring-forward resolved by taking a conflicted file WHOLE from one parent."""
    work, heads = pr_repo
    env = {**os.environ, **GIT_ENV}

    def git(*a, check=True):
        return subprocess.run(["git", *a], cwd=work, env=env,
                              capture_output=True, text=True, check=check).stdout.strip()

    git("checkout", "-q", "-B", "hand-edit", heads[-1])
    (work / "shared3.txt").write_text("authored version\n")
    git("add", "-A"), git("commit", "-qm", "authored touches shared3.txt")
    signoff = git("rev-parse", "HEAD")

    git("checkout", "-q", "main")
    (work / "shared3.txt").write_text("main version\n")
    git("add", "-A"), git("commit", "-qm", "main also touches shared3.txt")
    git("push", "-q", "origin", "main")

    git("checkout", "-q", "hand-edit")
    git("merge", "-q", "--no-ff", "-m", "Merge branch 'main' into hand-edit", "main", check=False)
    git("checkout", "--ours", "--", "shared3.txt")
    git("add", "-A")
    git("commit", "-q", "--no-edit")
    merge = git("rev-parse", "HEAD")
    git("push", "-q", "origin", f"HEAD:refs/pull/{PR_HAND_EDIT}/head")

    (work / "post-merge-fix.txt").write_text("fix\n")
    git("add", "-A"), git("commit", "-qm", "the fix after the hand-edited merge")
    fix = git("rev-parse", "HEAD")
    git("push", "-q", "origin", f"HEAD:refs/pull/{PR_HAND_EDIT}/head")

    git("checkout", "-q", "feature")
    return work, signoff, merge, fix


@pytest.fixture(scope="module")
def hand_edit_whole_theirs(pr_repo):
    """PR 20: the mirror of `hand_edit_whole` — the conflicted file taken WHOLE from the SECOND parent."""
    work, heads = pr_repo
    env = {**os.environ, **GIT_ENV}

    def git(*a, check=True):
        return subprocess.run(["git", *a], cwd=work, env=env,
                              capture_output=True, text=True, check=check).stdout.strip()

    git("checkout", "-q", "-B", "hand-edit-theirs", heads[-1])
    (work / "shared4.txt").write_text("authored version\n")
    git("add", "-A"), git("commit", "-qm", "authored touches shared4.txt")
    signoff = git("rev-parse", "HEAD")

    git("checkout", "-q", "main")
    (work / "shared4.txt").write_text("main version\n")
    git("add", "-A"), git("commit", "-qm", "main also touches shared4.txt")
    git("push", "-q", "origin", "main")

    git("checkout", "-q", "hand-edit-theirs")
    git("merge", "-q", "--no-ff", "-m", "Merge branch 'main' into hand-edit-theirs", "main", check=False)
    git("checkout", "--theirs", "--", "shared4.txt")
    git("add", "-A")
    git("commit", "-q", "--no-edit")
    merge = git("rev-parse", "HEAD")
    git("push", "-q", "origin", f"HEAD:refs/pull/{PR_HAND_EDIT_THEIRS}/head")

    git("checkout", "-q", "feature")
    return work, signoff, merge


@pytest.fixture(scope="module")
def merge_shapes(pr_repo):
    """The two merges the bound must DECLINE: an octopus, and one off main."""
    work, heads = pr_repo
    env = {**os.environ, **GIT_ENV}

    def git(*a):
        return subprocess.run(["git", *a], cwd=work, env=env,
                              capture_output=True, text=True, check=True).stdout.strip()

    def branch_with(name, pr, merge_args):
        git("checkout", "-q", "-B", f"side-{name}", heads[-1])
        (work / f"side-{name}.txt").write_text("side\n")
        git("add", "-A"), git("commit", "-qm", f"a side commit for {name}")
        git("checkout", "-q", "-B", name, heads[-1])
        git("merge", "-q", "--no-ff", "-m", f"{name} merge", *merge_args)
        (work / f"fix-{name}.txt").write_text("fix\n")
        git("add", "-A"), git("commit", "-qm", f"the fix after {name}")
        git("push", "-q", "origin", f"HEAD:refs/pull/{pr}/head")
        return git("rev-parse", "HEAD")

    # p1 = the signoff head, p2 on main, p3 a side branch: three parents, so
    # not the shape the merger lets through and not one to step over.
    octopus = branch_with("octopus", PR_OCTOPUS, ["origin/main", "side-octopus"])
    # Two parents, but the second is the branch's own work, not main.
    off_main = branch_with("offmain", PR_OFF_MAIN, ["side-offmain"])
    git("checkout", "-q", "feature")
    return work, heads[-1], octopus, off_main


@pytest.fixture(scope="module")
def residual(pr_repo):
    """PR 11: fix, THEN the bring-forward, THEN another fix — row 4's shape."""
    work, heads = pr_repo
    env = {**os.environ, **GIT_ENV}

    def git(*a):
        return subprocess.run(["git", *a], cwd=work, env=env,
                              capture_output=True, text=True, check=True).stdout.strip()

    git("checkout", "-q", "-B", "residual", heads[-1])
    (work / "authored-before.txt").write_text("before\n")
    git("add", "-A"), git("commit", "-qm", "an authored fix before the bring-forward")
    fix_before = git("rev-parse", "HEAD")
    git("merge", "-q", "--no-ff", "-m", "Merge branch 'main' into residual", "origin/main")
    merge = git("rev-parse", "HEAD")
    (work / "authored-after.txt").write_text("after\n")
    git("add", "-A"), git("commit", "-qm", "an authored fix after the bring-forward")
    fix_after = git("rev-parse", "HEAD")
    git("push", "-q", "origin", f"HEAD:refs/pull/{PR_RESIDUAL}/head")
    git("checkout", "-q", "feature")
    return work, heads[-1], fix_before, merge, fix_after


@pytest.fixture(scope="module")
def residual_reverse(pr_repo):
    """PR 12: the reverse — a fix before the bring-forward, none after."""
    work, heads = pr_repo
    env = {**os.environ, **GIT_ENV}

    def git(*a):
        return subprocess.run(["git", *a], cwd=work, env=env,
                              capture_output=True, text=True, check=True).stdout.strip()

    git("checkout", "-q", "-B", "residual-rev", heads[-1])
    (work / "authored-only-before.txt").write_text("before\n")
    git("add", "-A"), git("commit", "-qm", "the only authored fix, before the bring-forward")
    fix_before = git("rev-parse", "HEAD")
    git("merge", "-q", "--no-ff", "-m", "Merge branch 'main' into residual-rev", "origin/main")
    merge = git("rev-parse", "HEAD")
    git("push", "-q", "origin", f"HEAD:refs/pull/{PR_RESIDUAL_REVERSE}/head")
    git("checkout", "-q", "feature")
    return work, heads[-1], fix_before, merge


@pytest.fixture(scope="module")
def mixed(pr_repo):
    """PR 13: a real side-branch merge (not a bring-forward) plus a bring-forward."""
    work, heads = pr_repo
    env = {**os.environ, **GIT_ENV}

    def git(*a):
        return subprocess.run(["git", *a], cwd=work, env=env,
                              capture_output=True, text=True, check=True).stdout.strip()

    git("checkout", "-q", "-B", "mixed", heads[-1])
    git("checkout", "-q", "-B", "side-mixed", "mixed")
    (work / "side-authored.txt").write_text("side\n")
    git("add", "-A"), git("commit", "-qm", "authored on a side branch")
    git("checkout", "-q", "mixed")
    git("merge", "-q", "--no-ff", "-m", "a real off-main merge, not a bring-forward", "side-mixed")
    (work / "authored-trunk-1.txt").write_text("t1\n")
    git("add", "-A"), git("commit", "-qm", "authored trunk commit before the bring-forward")
    git("merge", "-q", "--no-ff", "-m", "Merge branch 'main' into mixed", "origin/main")
    (work / "authored-trunk-2.txt").write_text("t2\n")
    git("add", "-A"), git("commit", "-qm", "authored trunk commit after the bring-forward")
    head = git("rev-parse", "HEAD")
    git("push", "-q", "origin", f"HEAD:refs/pull/{PR_MIXED}/head")
    git("checkout", "-q", "feature")
    return work, heads[-1], head


@pytest.fixture(scope="module")
def empty_authored(pr_repo):
    """PR 14: a no-op off-main merge, then a bring-forward — no authored commit at all."""
    work, heads = pr_repo
    env = {**os.environ, **GIT_ENV}

    def git(*a):
        return subprocess.run(["git", *a], cwd=work, env=env,
                              capture_output=True, text=True, check=True).stdout.strip()

    git("checkout", "-q", "-B", "empty-authored", heads[-1])
    # A merge whose second parent is ALREADY an ancestor of the bound (an
    # earlier commit on this same feature branch, never on main): a real
    # two-parent merge that is not the bring-forward shape, and contributes
    # no commit of its own to the range.
    tree = git("rev-parse", "empty-authored^{tree}")
    noop_merge = git("commit-tree", tree, "-p", "empty-authored", "-p", heads[0],
                     "-m", "a no-op re-merge of an earlier point on this branch")
    git("update-ref", "refs/heads/empty-authored", noop_merge)
    git("checkout", "-q", "empty-authored")
    git("merge", "-q", "--no-ff", "-m", "Merge branch 'main' into empty-authored", "origin/main")
    head = git("rev-parse", "HEAD")
    git("push", "-q", "origin", f"HEAD:refs/pull/{PR_EMPTY_AUTHORED}/head")
    git("checkout", "-q", "feature")
    return work, heads[-1], head


@pytest.fixture(scope="module")
def resolved(pr_repo):
    """PR 15: a bring-forward whose merge genuinely resolves a conflict."""
    work, heads = pr_repo
    env = {**os.environ, **GIT_ENV}

    def git(*a, check=True):
        return subprocess.run(["git", *a], cwd=work, env=env,
                              capture_output=True, text=True, check=check).stdout.strip()

    git("checkout", "-q", "-B", "resolved", heads[-1])
    (work / "shared.txt").write_text("authored version\n")
    git("add", "-A"), git("commit", "-qm", "authored touches shared.txt")

    git("checkout", "-q", "main")
    (work / "shared.txt").write_text("main version\n")
    git("add", "-A"), git("commit", "-qm", "main also touches shared.txt")
    git("push", "-q", "origin", "main")

    git("checkout", "-q", "resolved")
    git("merge", "-q", "--no-ff", "-m", "Merge branch 'main' into resolved", "main", check=False)
    (work / "shared.txt").write_text("RESOLVED CONTENT\n")
    git("add", "-A")
    git("commit", "-q", "--no-edit")
    head = git("rev-parse", "HEAD")
    git("push", "-q", "origin", f"HEAD:refs/pull/{PR_RESOLVED}/head")
    git("checkout", "-q", "feature")
    return work, heads[-1], head


@pytest.fixture(scope="module")
def nested_main(pr_repo):
    """PR 16: a bring-forward, then a side merge that itself merged a NEWER main.

    A branch under a live claim merges main rather than rebasing, so a side
    branch carrying main content the bring-forward never touched is a shape
    the fleet produces, not an exotic one.
    """
    work, heads = pr_repo
    env = {**os.environ, **GIT_ENV}

    def git(*a):
        return subprocess.run(["git", *a], cwd=work, env=env,
                              capture_output=True, text=True, check=True).stdout.strip()

    git("checkout", "-q", "-B", "lab27", heads[-1])
    (work / "authored-lab27.txt").write_text("trunk\n")
    git("add", "-A"), git("commit", "-qm", "authored before the bring-forward")
    git("merge", "-q", "--no-ff", "-m", "Merge branch 'main' into lab27", "origin/main")

    git("checkout", "-q", "main")
    (work / "main-moved-again.txt").write_text("again\n")
    git("add", "-A"), git("commit", "-qm", "main moved again")
    git("push", "-q", "origin", "main")

    git("checkout", "-q", "-B", "side-newmain", "lab27")
    (work / "side-nested-authored.txt").write_text("side\n")
    git("add", "-A"), git("commit", "-qm", "side authored, nested main")
    git("merge", "-q", "--no-ff", "-m", "side merges the newer main", "main")

    git("checkout", "-q", "lab27")
    git("merge", "-q", "--no-ff", "-m", "lab27 merges the side branch", "side-newmain")
    head = git("rev-parse", "HEAD")
    git("push", "-q", "origin", f"HEAD:refs/pull/{PR_NESTED_MAIN}/head")
    git("checkout", "-q", "feature")
    return work, heads[-1], head


@pytest.fixture(scope="module")
def landed(pr_repo):
    """PR 17: a residual bring-forward whose authored commits later land on main.

    Same shape as `residual`, but after the PR merges, `origin/main` itself
    carries fix_before/fix_after by SHA — the everyday way a stale round gets
    re-run after the branch (or its work through another PR) has landed.
    """
    work, heads = pr_repo
    env = {**os.environ, **GIT_ENV}

    def git(*a):
        return subprocess.run(["git", *a], cwd=work, env=env,
                              capture_output=True, text=True, check=True).stdout.strip()

    git("checkout", "-q", "-B", "landed", heads[-1])
    (work / "authored-before-landed.txt").write_text("before\n")
    git("add", "-A"), git("commit", "-qm", "an authored fix before the bring-forward")
    git("merge", "-q", "--no-ff", "-m", "Merge branch 'main' into landed", "origin/main")
    (work / "authored-after-landed.txt").write_text("after\n")
    git("add", "-A"), git("commit", "-qm", "an authored fix after the bring-forward")
    head = git("rev-parse", "HEAD")
    git("push", "-q", "origin", f"HEAD:refs/pull/{PR_LANDED}/head")

    # The PR lands: its tip merges into main for real, so fix_before/fix_after
    # become ancestors of origin/main by SHA, not merely brought forward.
    git("checkout", "-q", "main")
    git("merge", "-q", "--no-ff", "-m", "Merge pull request: landed", "landed")
    git("push", "-q", "origin", "main")

    git("checkout", "-q", "feature")
    return work, heads[-1], head


@pytest.fixture(scope="module")
def two_residual_bring_forwards(pr_repo):
    """PR 21: two bring-forwards reachable only through the Resolution loop, never the stepping loop."""
    work, heads = pr_repo
    env = {**os.environ, **GIT_ENV}

    def git(*a):
        return subprocess.run(["git", *a], cwd=work, env=env,
                              capture_output=True, text=True, check=True).stdout.strip()

    git("checkout", "-q", "-B", "two-bf", heads[-1])
    (work / "authored-before-2bf.txt").write_text("before\n")
    git("add", "-A"), git("commit", "-qm", "an authored fix before either bring-forward")
    git("merge", "-q", "--no-ff", "-m", "Merge branch 'main' into two-bf (first)", "origin/main")

    git("checkout", "-q", "main")
    (work / "main-moved-again-2bf.txt").write_text("again\n")
    git("add", "-A"), git("commit", "-qm", "main moved again before the second bring-forward")
    git("push", "-q", "origin", "main")

    git("checkout", "-q", "two-bf")
    git("merge", "-q", "--no-ff", "-m", "Merge branch 'main' into two-bf (second)", "origin/main")
    head = git("rev-parse", "HEAD")
    git("push", "-q", "origin", f"HEAD:refs/pull/{PR_TWO_BF}/head")

    git("checkout", "-q", "feature")
    return work, heads[-1], head


FAKE_GH = f"#!{sys.executable}\n" + r'''import json, os, sys
args = sys.argv[1:]
if args[:2] == ["pr", "view"]:
    bases = json.loads(os.environ.get("FAKE_BASES", "{}"))
    base = bases.get(args[2], "main")
    if base is None:
        sys.stderr.write("GraphQL: Could not resolve to a PullRequest\n")
        sys.exit(1)
    sys.stdout.write(base)
    sys.exit(0)
sys.exit(1)
'''

_GH_BIN = ""


@pytest.fixture(scope="module", autouse=True)
def _fake_gh(tmp_path_factory):
    """`gh pr view --json baseRefName`: every PR here is based on main unless FAKE_BASES says otherwise."""
    global _GH_BIN
    d = tmp_path_factory.mktemp("bin")
    (d / "gh").write_text(FAKE_GH)
    (d / "gh").chmod(0o755)
    _GH_BIN = str(d)
    yield


def run(repo, *args, out=None, bases=None):
    argv = [str(SCRIPT), *args]
    if out is not None:
        argv.append(str(out))
    env = {**os.environ, **GIT_ENV,
           "PATH": f"{_GH_BIN}{os.pathsep}{os.environ['PATH']}",
           "FAKE_BASES": json.dumps(bases or {})}
    return subprocess.run(argv, cwd=repo, env=env, capture_output=True, text=True)


def test_the_default_package_is_the_whole_change(pr_repo, tmp_path):
    repo, heads = pr_repo
    out = tmp_path / "whole.diff"
    proc = run(repo, PR, heads[-1], out=out)
    assert proc.returncode == 0, proc.stderr
    assert "3 commit(s)" in proc.stdout
    assert "round 0" in out.read_text()


def test_since_narrows_the_package_to_the_fix(pr_repo, tmp_path):
    repo, heads = pr_repo
    out = tmp_path / "fix.diff"
    proc = run(repo, "--since", heads[1], PR, heads[-1], out=out)
    assert proc.returncode == 0, proc.stderr
    assert "1 commit(s)" in proc.stdout
    body = out.read_text()
    assert "round 2" in body and "round 0" not in body


def test_a_since_the_head_does_not_descend_from_is_refused(pr_repo, tmp_path):
    repo, heads = pr_repo
    out = tmp_path / "unrelated.diff"
    proc = run(repo, "--since", "origin/main", PR, heads[-1], out=out)
    assert proc.returncode == 2
    assert "not an ancestor" in proc.stderr
    assert not out.exists()


def test_an_empty_since_is_the_bare_flag_not_the_whole_pr(pr_repo, tmp_path):
    """An unset variable must not silently reinstate the whole-PR package."""
    repo, heads = pr_repo
    proc = run(repo, "--since", "", PR, heads[-1], out=tmp_path / "empty.diff")
    assert proc.returncode == 2
    assert "--since needs a sha" in proc.stderr


def test_a_since_that_is_the_head_refuses_rather_than_an_empty_package(pr_repo, tmp_path):
    repo, heads = pr_repo
    out = tmp_path / "nothing.diff"
    proc = run(repo, "--since", heads[-1], PR, heads[-1], out=out)
    assert proc.returncode == 2
    assert "nothing moved" in proc.stderr


def test_a_refusal_leaves_a_file_the_caller_named_alone(pr_repo, tmp_path):
    """Only a path the script chose is the script's to remove."""
    repo, heads = pr_repo
    out = tmp_path / "mine.diff"
    out.write_text("the caller's own file\n")
    proc = run(repo, "--since", heads[-1], PR, heads[-1], out=out)
    assert proc.returncode == 2
    assert out.read_text() == "the caller's own file\n"


def test_a_bad_since_is_refused_before_any_range(pr_repo, tmp_path):
    repo, heads = pr_repo
    proc = run(repo, "--since", "deadbeef", PR, heads[-1], out=tmp_path / "bad.diff")
    assert proc.returncode == 2
    assert "bad --since" in proc.stderr


def test_the_auto_named_package_lands_in_the_prs_workspace(pr_repo):
    repo, heads = pr_repo
    env = {**os.environ, **GIT_ENV}

    def git(*a):
        return subprocess.run(["git", *a], cwd=repo, env=env,
                              capture_output=True, text=True, check=True).stdout.strip()

    proc = run(repo, PR, heads[-1])
    assert proc.returncode == 0, proc.stderr
    base = git("rev-parse", "--short", git("merge-base", "origin/main", heads[-1]))
    head = git("rev-parse", "--short", heads[-1])
    out = repo / ".aos" / f"pr-{PR}" / f"review-{base}..{head}.diff"
    assert str(out) in proc.stdout, proc.stdout
    assert out.exists(), sorted((repo / ".aos").rglob("*"))
    assert "round 0" in out.read_text()


def test_a_since_under_a_bring_forward_is_bounded_on_the_merge(bring_forward, tmp_path):
    """The signoff head is the merge's FIRST parent, so the raw range carries main."""
    repo, signoff, _merge, fix = bring_forward
    out = tmp_path / "bf.diff"
    proc = run(repo, "--since", signoff, PR_BF, fix, out=out)
    assert proc.returncode == 0, proc.stderr
    assert "1 commit(s)" in proc.stdout, proc.stdout
    body = out.read_text()
    assert "the fix the reopen asked for" in body
    assert "elsewhere.txt" not in body, "main's landed work is in the package"


def test_a_bring_forward_that_carried_no_fix_is_nothing_moved(bring_forward, tmp_path):
    repo, signoff, merge, _fix = bring_forward
    out = tmp_path / "none.diff"
    proc = run(repo, "--since", signoff, PR_BF, merge, out=out)
    assert proc.returncode == 2, proc.stdout
    assert "nothing moved" in proc.stderr, proc.stderr
    assert not out.exists()


def test_a_hand_edited_bring_forward_with_no_separate_fix_is_not_nothing_moved(hand_edit_whole, tmp_path):
    """The merge itself is the only round content: stepping over it would silently drop it."""
    repo, signoff, merge, _fix = hand_edit_whole
    out = tmp_path / "hand-edit-bare.diff"
    proc = run(repo, "--since", signoff, PR_HAND_EDIT, merge, out=out)
    assert proc.returncode == 0, proc.stdout + proc.stderr
    body = out.read_text()
    assert "carries nothing of its own" not in body, body
    assert "main version" in body, "main's discarded change must still be visible"


def test_a_hand_edit_taken_whole_from_one_parent_is_not_hidden_by_cc(hand_edit_whole, tmp_path):
    """`--cc` shows nothing for a file identical to one parent — replay the
    merge instead so a whole-side resolution still shows what it discarded."""
    repo, signoff, _merge, fix = hand_edit_whole
    out = tmp_path / "hand-edit-fix.diff"
    proc = run(repo, "--since", signoff, PR_HAND_EDIT, fix, out=out)
    assert proc.returncode == 0, proc.stdout + proc.stderr
    body = out.read_text()
    assert "## Resolution" in body, body
    assert "carries nothing of its own" not in body, body
    assert "main version" in body, "main's discarded change must still be visible"
    assert "the fix after the hand-edited merge" in body


def test_a_hand_edit_taken_whole_from_the_second_parent_is_not_hidden_by_cc(hand_edit_whole_theirs, tmp_path):
    """The mirror of the parent-1 case, checked by diff side, not mere presence."""
    repo, signoff, merge = hand_edit_whole_theirs
    out = tmp_path / "hand-edit-theirs.diff"
    proc = run(repo, "--since", signoff, PR_HAND_EDIT_THEIRS, merge, out=out)
    assert proc.returncode == 0, proc.stdout + proc.stderr
    body = out.read_text()
    assert "carries nothing of its own" not in body, body
    assert "\n-authored version\n" in body, "the authored side must show as discarded"
    assert "\n main version\n" in body, "the kept side must be unchanged, not re-added"


def _spy_git(tmp_path, body):
    """A `git` wrapper placed first on PATH: run `body`, then exec the real git."""
    real_git = shutil.which("git")
    spy_dir = tmp_path / "spybin"
    spy_dir.mkdir()
    (spy_dir / "git").write_text(f'#!/usr/bin/env bash\n{body}\nexec "{real_git}" "$@"\n')
    (spy_dir / "git").chmod(0o755)
    return spy_dir


def _run_with_spy(repo, spy_dir, *args, out):
    argv = [str(SCRIPT), *args, str(out)]
    env = {**os.environ, **GIT_ENV,
           "PATH": f"{spy_dir}{os.pathsep}{_GH_BIN}{os.pathsep}{os.environ['PATH']}",
           "FAKE_BASES": "{}"}
    return subprocess.run(argv, cwd=repo, env=env, capture_output=True, text=True)


def test_the_git_version_guard_checks_once_per_run(hand_edit_whole, tmp_path):
    """A check only inside `bf_replay_diff`'s own subshell reruns per bring-forward, not once."""
    repo, signoff, merge, _fix = hand_edit_whole
    log = tmp_path / "version-calls.log"
    spy_dir = _spy_git(tmp_path, f'[ "$1" = "--version" ] && echo x >> "{log}"')
    out = tmp_path / "spy.diff"
    proc = _run_with_spy(repo, spy_dir, "--since", signoff, PR_HAND_EDIT, merge, out=out)
    assert proc.returncode == 0, proc.stdout + proc.stderr
    calls = log.read_text().count("x") if log.exists() else 0
    assert calls == 1, f"git --version ran {calls} time(s) in one script run"


def test_the_residual_block_checks_git_version_once_for_two_bring_forwards(two_residual_bring_forwards, tmp_path):
    """Pins the bare `require_merge_tree` above the Resolution loop, unreached by the stepping loop here."""
    repo, signoff, head = two_residual_bring_forwards
    log = tmp_path / "version-calls-2bf.log"
    spy_dir = _spy_git(tmp_path, f'[ "$1" = "--version" ] && echo x >> "{log}"')
    out = tmp_path / "twobf.diff"
    proc = _run_with_spy(repo, spy_dir, "--since", signoff, PR_TWO_BF, head, out=out)
    assert proc.returncode == 0, proc.stdout + proc.stderr
    calls = log.read_text().count("x") if log.exists() else 0
    assert calls == 1, f"git --version ran {calls} time(s) for two residual bring-forwards"


def test_a_non_hex_replayed_tree_id_is_refused(hand_edit_whole, tmp_path):
    """Garbage on `git merge-tree`'s first line must be refused, not fed to `git diff` as a revision."""
    repo, signoff, merge, _fix = hand_edit_whole
    spy_dir = _spy_git(tmp_path, 'if [ "$1" = "merge-tree" ]; then echo "not-a-tree-id"; exit 0; fi')
    out = tmp_path / "badtree.diff"
    proc = _run_with_spy(repo, spy_dir, "--since", signoff, PR_HAND_EDIT, merge, out=out)
    assert proc.returncode == 2, proc.stdout + proc.stderr
    assert "not-a-tree-id" in proc.stderr, proc.stderr


def test_a_merge_tree_warning_on_stderr_is_not_the_tree_id(hand_edit_whole, tmp_path):
    """The replay reads the tree id from `-z` stdout only: a stderr line first must not become it."""
    repo, signoff, merge, _fix = hand_edit_whole
    spy_dir = _spy_git(tmp_path, 'if [ "$1" = "merge-tree" ]; then echo "warning: noise" >&2; fi')
    out = tmp_path / "noisy.diff"
    proc = _run_with_spy(repo, spy_dir, "--since", signoff, PR_HAND_EDIT, merge, out=out)
    assert proc.returncode == 0, proc.stdout + proc.stderr
    assert "main version" in out.read_text()


def test_a_failed_merge_tree_reports_its_own_stderr_and_runs_once(hand_edit_whole, tmp_path):
    """The failure message is the first run's stderr: the replay is never run a second time to find it."""
    repo, signoff, merge, _fix = hand_edit_whole
    log = tmp_path / "merge-tree.log"
    spy_dir = _spy_git(tmp_path, f'if [ "$1" = "merge-tree" ]; then echo x >> "{log}"; echo "fatal: boom" >&2; exit 128; fi')
    out = tmp_path / "failed.diff"
    proc = _run_with_spy(repo, spy_dir, "--since", signoff, PR_HAND_EDIT, merge, out=out)
    assert proc.returncode == 2, proc.stdout + proc.stderr
    assert "git merge-tree failed (128)" in proc.stderr and "fatal: boom" in proc.stderr, proc.stderr
    assert log.read_text().count("x") == 1


def test_a_replay_failure_in_the_resolution_section_does_not_truncate_the_package(residual, tmp_path):
    """A mid-write replay failure must not leave a half-written file at the caller's path."""
    repo, signoff, _fix_before, _merge, fix_after = residual
    spy_dir = _spy_git(tmp_path, 'if [ "$1" = "merge-tree" ]; then echo "not-a-tree-id"; exit 0; fi')
    out = tmp_path / "mine.diff"
    out.write_text("the caller's own file\n")
    proc = _run_with_spy(repo, spy_dir, "--since", signoff, PR_RESIDUAL, fix_after, out=out)
    assert proc.returncode != 0, proc.stdout
    assert out.read_text() == "the caller's own file\n", out.read_text()


def test_a_failing_git_inside_the_authored_delta_write_block_leaves_no_output(residual, tmp_path):
    """A `set -e` swallowed by a `(…) > "$tmp" || {…}` shape lets a failing
    git run to completion and moves a partial package into place with rc=0."""
    repo, signoff, _fix_before, _merge, fix_after = residual
    spy_dir = _spy_git(tmp_path, 'if [ "$1" = "diff" ] && [ "$2" = "--stat" ]; then echo "boom" >&2; exit 9; fi')
    out = tmp_path / "authored-fail.diff"
    proc = _run_with_spy(repo, spy_dir, "--since", signoff, PR_RESIDUAL, fix_after, out=out)
    assert proc.returncode != 0, proc.stdout
    assert not out.exists(), out.read_text()
    assert not list(tmp_path.glob("*.tmp.*")), list(tmp_path.glob("*.tmp.*"))


def test_a_failing_git_inside_the_plain_write_block_leaves_no_output(pr_repo, tmp_path):
    """The mirror of the authored-delta case for the no-bring-forward path."""
    repo, heads = pr_repo
    spy_dir = _spy_git(tmp_path, 'if [ "$1" = "diff" ] && [ "$2" = "--stat" ]; then echo "boom" >&2; exit 9; fi')
    out = tmp_path / "plain-fail.diff"
    proc = _run_with_spy(repo, spy_dir, PR, heads[-1], out=out)
    assert proc.returncode != 0, proc.stdout
    assert not out.exists(), out.read_text()
    assert not list(tmp_path.glob("*.tmp.*")), list(tmp_path.glob("*.tmp.*"))


def test_a_package_too_big_for_one_round_says_so_and_names_the_flag(pr_repo, tmp_path):
    repo, heads = pr_repo
    env = {**os.environ, **GIT_ENV}

    def git(*a):
        return subprocess.run(["git", *a], cwd=repo, env=env,
                              capture_output=True, text=True, check=True).stdout.strip()

    small = run(repo, PR, heads[-1], out=tmp_path / "small.diff")
    assert small.returncode == 0, small.stderr
    assert "--since" not in small.stderr, small.stderr

    # A branch of its own: `feature` is the module fixture's, and every other
    # test in here reads it.
    git("checkout", "-q", "-B", "fat", heads[-1])
    (repo / "fat.txt").write_text("x" * 200_000 + "\n")
    git("add", "-A"), git("commit", "-qm", "a round nobody can read closely")
    fat_head = git("rev-parse", "HEAD")
    git("checkout", "-q", "feature")

    out = tmp_path / "big.diff"
    proc = run(repo, PR, fat_head, out=out)
    assert proc.returncode == 0, proc.stderr
    assert "--since" in proc.stderr, proc.stderr


def test_an_octopus_merge_is_not_stepped_over(merge_shapes, tmp_path):
    """Stepping one would drop every parent past the second, and say nothing."""
    repo, signoff, octopus, _ = merge_shapes
    out = tmp_path / "octopus.diff"
    proc = run(repo, "--since", signoff, PR_OCTOPUS, octopus, out=out)
    assert proc.returncode == 0, proc.stderr
    assert "bounded on" not in proc.stderr, proc.stderr
    assert "side-octopus.txt" in out.read_text(), out.read_text()


def test_a_merge_whose_second_parent_is_off_main_is_not_a_bring_forward(merge_shapes, tmp_path):
    repo, signoff, _, off_main = merge_shapes
    out = tmp_path / "offmain.diff"
    proc = run(repo, "--since", signoff, PR_OFF_MAIN, off_main, out=out)
    assert proc.returncode == 0, proc.stderr
    assert "bounded on" not in proc.stderr, proc.stderr
    assert "side-offmain.txt" in out.read_text(), out.read_text()


def test_a_residual_bring_forward_excludes_main_whichever_side_the_fix_is_on(residual, tmp_path):
    """A fix BOTH before and after the merge: main's work must not leak either way."""
    repo, signoff, _fix_before, _merge, fix_after = residual
    out = tmp_path / "residual.diff"
    proc = run(repo, "--since", signoff, PR_RESIDUAL, fix_after, out=out)
    assert proc.returncode == 0, proc.stderr
    body = out.read_text()
    assert "elsewhere.txt" not in body, "main's landed work is in the package"
    assert "authored-before.txt" in body
    assert "authored-after.txt" in body


def test_a_residual_bring_forward_with_only_a_fix_before_it(residual_reverse, tmp_path):
    """The reverse: no fix after the merge, so the old bound-stepping loop never fires."""
    repo, signoff, _fix_before, merge = residual_reverse
    out = tmp_path / "residual-rev.diff"
    proc = run(repo, "--since", signoff, PR_RESIDUAL_REVERSE, merge, out=out)
    assert proc.returncode == 0, proc.stderr
    body = out.read_text()
    assert "elsewhere.txt" not in body, "main's landed work is in the package"
    assert "authored-only-before.txt" in body


def test_a_residual_bring_forward_reports_an_empty_resolution(residual, tmp_path):
    out = tmp_path / "residual-resolution.diff"
    repo, signoff, _fix_before, _merge, fix_after = residual
    proc = run(repo, "--since", signoff, PR_RESIDUAL, fix_after, out=out)
    assert proc.returncode == 0, proc.stderr
    assert "carries nothing of its own" in out.read_text()


def test_a_real_side_merge_survives_a_bring_forward_elsewhere_in_range(mixed, tmp_path):
    """A non-bring-forward merge's own authored content must not be dropped too."""
    repo, signoff, head = mixed
    out = tmp_path / "mixed.diff"
    proc = run(repo, "--since", signoff, PR_MIXED, head, out=out)
    assert proc.returncode == 0, proc.stderr
    body = out.read_text()
    assert "elsewhere.txt" not in body, "main's landed work is in the package"
    assert "side-authored.txt" in body, "the side branch's own authored content was dropped"
    assert "authored-trunk-1.txt" in body
    assert "authored-trunk-2.txt" in body


def test_an_empty_authored_range_does_not_crash_under_set_u(empty_authored, tmp_path):
    """bash 3.2 + set -u aborts on an unguarded empty array expansion."""
    repo, signoff, head = empty_authored
    out = tmp_path / "empty-authored.diff"
    proc = run(repo, "--since", signoff, PR_EMPTY_AUTHORED, head, out=out)
    assert proc.returncode == 0, proc.stderr
    assert "wrote " in proc.stdout, proc.stdout
    assert out.exists()


def test_an_authored_delta_wholly_landed_on_main_says_so(landed, tmp_path):
    """An authored delta that lands on main must not read as nothing to review."""
    repo, signoff, head = landed
    out = tmp_path / "landed.diff"
    proc = run(repo, "--since", signoff, PR_LANDED, head, out=out)
    assert proc.returncode == 2, proc.stdout
    assert "already on main" in proc.stderr, proc.stderr
    assert not out.exists()


def test_the_plain_path_wholly_landed_on_main_says_so(landed, tmp_path):
    """No `--since`: a head already an ancestor of main must not write an empty package."""
    repo, _signoff, head = landed
    out = tmp_path / "plain-landed.diff"
    proc = run(repo, PR_LANDED, head, out=out)
    assert proc.returncode == 2, proc.stdout
    assert "already on main" in proc.stderr, proc.stderr
    assert not out.exists()


def test_a_resolution_that_actually_resolves_is_shown(resolved, tmp_path):
    """A `cc=""` planted in place of the real diff-tree call must redden this."""
    repo, signoff, head = resolved
    out = tmp_path / "resolved.diff"
    proc = run(repo, "--since", signoff, PR_RESOLVED, head, out=out)
    assert proc.returncode == 0, proc.stderr
    body = out.read_text()
    assert "RESOLVED CONTENT" in body
    assert "carries nothing of its own" not in body


def test_main_reached_only_through_a_second_merge_still_excludes(nested_main, tmp_path):
    """Excluding only the DETECTED bring-forward's second parent misses this."""
    repo, signoff, head = nested_main
    out = tmp_path / "nested-main.diff"
    proc = run(repo, "--since", signoff, PR_NESTED_MAIN, head, out=out)
    assert proc.returncode == 0, proc.stderr
    body = out.read_text()
    assert "elsewhere.txt" not in body, "main's original landed work is in the package"
    assert "main-moved-again.txt" not in body, "main's work via a second merge is in the package"
    assert "authored-lab27.txt" in body
    assert "side-nested-authored.txt" in body


def test_a_wide_since_package_warns_too(pr_repo, tmp_path):
    """`--since` does not always bound, so it cannot switch the size line off."""
    repo, heads = pr_repo
    env = {**os.environ, **GIT_ENV}

    def git(*a):
        return subprocess.run(["git", *a], cwd=repo, env=env,
                              capture_output=True, text=True, check=True).stdout.strip()

    git("checkout", "-q", "-B", "wide", heads[-1])
    (repo / "wide.txt").write_text("x" * 200_000 + "\n")
    git("add", "-A"), git("commit", "-qm", "a wide round")
    wide_head = git("rev-parse", "HEAD")
    git("checkout", "-q", "feature")

    proc = run(repo, "--since", heads[-1], PR, wide_head, out=tmp_path / "wide.diff")
    assert proc.returncode == 0, proc.stderr
    assert "more than one round reads closely" in proc.stderr, proc.stderr


# --- the base is the PR's own, never `main` ---------------------------------

PR_STACKED = "18"


@pytest.fixture(scope="module")
def stacked(pr_repo):
    """PR 18: a branch cut from `stack`, which is itself ahead of main."""
    work, _heads = pr_repo
    env = {**os.environ, **GIT_ENV}

    def git(*a):
        return subprocess.run(["git", *a], cwd=work, env=env,
                              capture_output=True, text=True, check=True).stdout.strip()

    git("checkout", "-q", "-B", "stack", "origin/main")
    (work / "stack-only.txt").write_text("stack\n")
    git("add", "-A"), git("commit", "-qm", "work that belongs to the stack, not this PR")
    git("push", "-q", "origin", "stack")
    (work / "pr-on-stack.txt").write_text("mine\n")
    git("add", "-A"), git("commit", "-qm", "the PR's own commit")
    head = git("rev-parse", "HEAD")
    git("push", "-q", "origin", f"HEAD:refs/pull/{PR_STACKED}/head")
    git("fetch", "-q", "origin")
    git("checkout", "-q", "feature")
    return work, head


def test_the_default_base_comes_from_the_prs_baseRefName(stacked, tmp_path):
    repo, head = stacked
    out = tmp_path / "stacked.diff"
    proc = run(repo, PR_STACKED, head, out=out, bases={PR_STACKED: "stack"})
    assert proc.returncode == 0, proc.stderr
    assert "1 commit(s)" in proc.stdout, proc.stdout
    assert "stack-only.txt" not in out.read_text(), out.read_text()
    assert "pr-on-stack.txt" in out.read_text()


def test_an_explicit_base_overrides_the_forge_read(stacked, tmp_path):
    repo, head = stacked
    out = tmp_path / "explicit.diff"
    proc = run(repo, "--base", "stack", PR_STACKED, head, out=out, bases={PR_STACKED: "main"})
    assert proc.returncode == 0, proc.stderr
    assert "1 commit(s)" in proc.stdout, proc.stdout
    assert "stack-only.txt" not in out.read_text()


def test_a_baseRefName_the_forge_will_not_answer_refuses(stacked, tmp_path):
    repo, head = stacked
    out = tmp_path / "unread.diff"
    proc = run(repo, PR_STACKED, head, out=out, bases={PR_STACKED: None})
    assert proc.returncode == 2, proc.stdout + proc.stderr
    assert "baseRefName" in proc.stderr, proc.stderr
    assert not out.exists()
