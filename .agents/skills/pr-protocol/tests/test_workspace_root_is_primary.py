"""The fleet's workspace resolves to the primary checkout, from any worktree."""
from __future__ import annotations

import os
import subprocess
from pathlib import Path

import pytest

SKILL = Path(__file__).resolve().parents[1]
SCRIPTS = SKILL / "scripts"

# `issue-brief.sh` shells out to `gh` after it resolves the root. The root is
# what is under test, so gh is stubbed to the smallest thing that lets the
# script reach its write — not faked in detail.
FAKE_GH = "#!/bin/sh\necho '{}'\n"


@pytest.fixture
def repo(tmp_path):
    primary = tmp_path / "primary"
    primary.mkdir()
    run = lambda *a, **kw: subprocess.run(a, cwd=kw.pop("cwd", primary), check=True,
                                          capture_output=True, text=True, **kw)
    run("git", "init", "-q", "-b", "main")
    run("git", "config", "user.email", "t@example.invalid")
    run("git", "config", "user.name", "t")
    (primary / "seed").write_text("x\n")
    run("git", "add", "seed")
    run("git", "commit", "-qm", "seed")

    wt = primary / ".claude" / "worktrees" / "probe"
    run("git", "worktree", "add", "-q", "--detach", str(wt), "HEAD")

    bin_dir = tmp_path / "bin"
    bin_dir.mkdir()
    gh = bin_dir / "gh"
    gh.write_text(FAKE_GH)
    gh.chmod(0o755)

    env = dict(os.environ, PATH=f"{bin_dir}:{os.environ['PATH']}")
    return primary, wt, env


def _run(script: str, arg: str, cwd: Path, env: dict) -> str:
    proc = subprocess.run([str(SCRIPTS / script), arg], cwd=cwd, env=env,
                          capture_output=True, text=True)
    assert proc.returncode == 0, f"{script} exited {proc.returncode}: {proc.stderr}"
    return proc.stdout.strip()


def test_workspace_from_a_worktree_lands_in_the_primary_checkout(repo):
    primary, wt, env = repo
    out = Path(_run("aos-workspace.sh", "1319", wt, env))
    assert out == primary / ".aos" / "pr-1319", (
        f"workspace resolved to {out}. A path under the worktree is reaped with "
        f"the tree, taking the handoff pr-protocol's recovery contract reads.")
    assert not (wt / ".aos").exists(), f"a second workspace was created under {wt}"


def test_workspace_from_a_worktree_SUBDIRECTORY_lands_in_the_primary_checkout(repo):
    primary, wt, env = repo
    sub = wt / "deep" / "deeper"
    sub.mkdir(parents=True)
    out = Path(_run("aos-workspace.sh", "1319", sub, env))
    assert out == primary / ".aos" / "pr-1319", f"workspace resolved to {out}"


def test_workspace_from_the_primary_checkout_is_unchanged(repo):
    primary, _wt, env = repo
    out = Path(_run("aos-workspace.sh", "fleet", primary, env))
    assert out == primary / ".aos" / "fleet"


def test_issue_brief_writes_into_the_primary_checkout_from_a_worktree(repo):
    primary, wt, env = repo
    _run("issue-brief.sh", "1207", wt, env)
    assert (primary / ".aos" / "issue-1207" / "brief.md").exists(), (
        "issue-brief.sh wrote its brief somewhere other than the primary "
        "checkout's workspace")
    assert not (wt / ".aos").exists(), f"a second workspace was created under {wt}"


@pytest.mark.parametrize("where", ["root", "subdir"])
def test_issue_brief_reports_an_absolute_path(repo, where):
    primary, _wt, env = repo
    cwd = primary if where == "root" else primary / "docs"
    if where == "subdir":
        cwd.mkdir()
    out = _run("issue-brief.sh", "1207", cwd, env)
    reported = out.split("wrote ", 1)[1].rsplit(": ", 1)[0]
    assert reported.startswith("/"), (
        f"issue-brief.sh reported {reported!r}, a path relative to its own cwd. "
        f"A reader resolving it from anywhere else gets the wrong file or none.")
    assert Path(reported) == primary / ".aos" / "issue-1207" / "brief.md"
