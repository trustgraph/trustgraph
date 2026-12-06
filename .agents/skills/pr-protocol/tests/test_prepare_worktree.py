"""prepare-worktree.sh: find and check the primary, then run the repo hook in the tree."""
from __future__ import annotations

import os
import subprocess
from pathlib import Path

import pytest

SCRIPTS = Path(__file__).resolve().parents[1] / "scripts"
PREPARE = SCRIPTS / "prepare-worktree.sh"
CREATE = SCRIPTS / "create-worktree.sh"
FIXTURE_CONFIG = Path(__file__).with_name("fixture.aos-pr-skills.env")


def _git(cwd: Path, *args: str) -> str:
    return subprocess.run(["git", *args], cwd=cwd, check=True, capture_output=True, text=True).stdout.strip()


@pytest.fixture
def primary(tmp_path: Path) -> Path:
    main = tmp_path / "main"
    main.mkdir()
    _git(main, "init", "-q", "-b", "main")
    (main / ".gitignore").write_text("/CLAUDE.local.md\n.env\n")
    _git(main, "add", ".")
    _git(main, "-c", "user.email=t@t", "-c", "user.name=t", "commit", "-qm", "init")
    (main / "CLAUDE.local.md").write_text("machine notes\n")
    (main / ".env").write_text("WORKERS=6\n")
    return main


@pytest.fixture
def outside(primary: Path, tmp_path: Path) -> Path:
    """A tree a harness added outside the primary, as T3 does under ~/.t3/worktrees."""
    tree = tmp_path / "t3" / "main" / "t3-abc"
    _git(primary, "worktree", "add", "-q", "--detach", str(tree))
    return tree


def _prepare(*args: str, cwd: Path, env: dict[str, str] | None = None) -> subprocess.CompletedProcess:
    return subprocess.run([str(PREPARE), *args], cwd=cwd, env=env, capture_output=True, text=True, timeout=60)


def _hook_env(tmp_path: Path, hook: str) -> dict[str, str]:
    config = tmp_path / "hook.aos-pr-skills.env"
    config.write_text(FIXTURE_CONFIG.read_text() + f'AOS_WORKTREE_HOOK="{hook}"\n')
    return {**os.environ, "AOS_PR_SKILLS_ENV": str(config)}


def test_a_repo_with_no_hook_links_and_copies_nothing(primary, outside):
    r = _prepare(cwd=outside)
    assert r.returncode == 0, r.stderr
    assert r.stderr == ""
    assert not (outside / "CLAUDE.local.md").exists()
    assert not (outside / ".env").exists()


def test_the_hook_runs_in_the_tree_root_with_the_primary_and_the_tree(primary, outside, tmp_path):
    env = _hook_env(tmp_path, 'pwd -P > hook.out; echo \\$AOS_PRIMARY >> hook.out; echo \\$AOS_WORKTREE >> hook.out')
    r = _prepare(str(outside), cwd=primary.parent, env=env)
    assert r.returncode == 0, r.stderr
    assert (outside / "hook.out").read_text().split() == [str(outside.resolve()), str(primary.resolve()),
                                                         str(outside.resolve())]
    assert not (outside / ".env").exists()


def test_a_named_primary_reaches_the_hook(primary, outside, tmp_path):
    env = _hook_env(tmp_path, "echo \\$AOS_PRIMARY > hook.out")
    assert _prepare("--primary", str(primary), cwd=outside, env=env).returncode == 0
    assert (outside / "hook.out").read_text().strip() == str(primary.resolve())


def test_a_primary_from_another_repo_is_refused(primary, outside, tmp_path):
    other = tmp_path / "other"
    other.mkdir()
    _git(other, "init", "-q")
    r = _prepare("--primary", str(other), cwd=outside, env=_hook_env(tmp_path, "touch hook.out"))
    assert r.returncode == 2
    assert "is not the checkout" in r.stderr
    assert not (outside / "hook.out").exists()


@pytest.mark.parametrize("args", [["--bogus"], ["a", "b"], ["--primary"], ["/no/such/dir"]])
def test_bad_usage_exits_2(primary, outside, args):
    assert _prepare(*args, cwd=outside).returncode == 2


def test_a_subdirectory_is_not_a_worktree_root(primary, outside):
    (outside / "sub").mkdir()
    r = _prepare(cwd=outside / "sub")
    assert r.returncode == 2
    assert "not the root" in r.stderr


def test_a_failing_hook_warns_and_exits_1(primary, outside, tmp_path):
    (outside / "prep.sh").write_text("exit 3\n")
    r = _prepare(cwd=outside, env=_hook_env(tmp_path, "bash prep.sh"))
    assert r.returncode == 1
    assert "AOS_WORKTREE_HOOK failed: bash prep.sh" in r.stderr
    assert "is not ready" in r.stderr


def test_a_hook_command_that_is_missing_exits_1(primary, outside, tmp_path):
    r = _prepare(cwd=outside, env=_hook_env(tmp_path, "./missing.sh"))
    assert r.returncode == 1
    assert "AOS_WORKTREE_HOOK failed: ./missing.sh" in r.stderr


def test_create_worktree_prepares_the_tree_it_cuts(primary, tmp_path):
    origin = tmp_path / "origin.git"
    subprocess.run(["git", "init", "-q", "--bare", str(origin)], check=True)
    _git(primary, "remote", "add", "origin", str(origin))
    (primary / "prep.sh").write_text('basename "$PWD" > hook.out; echo hook-stdout\n')
    _git(primary, "add", "prep.sh")
    _git(primary, "-c", "user.email=t@t", "-c", "user.name=t", "commit", "-qm", "hook")
    _git(primary, "push", "-q", "origin", "main")
    env = _hook_env(tmp_path, "bash prep.sh")
    r = subprocess.run([str(CREATE), "feat-h", "--repo", str(primary)], env=env, capture_output=True, text=True)
    dest = primary / ".claude" / "worktrees" / "feat-h"
    assert r.returncode == 0, r.stderr
    assert r.stdout.strip().splitlines() == [str(dest)]
    assert (dest / "hook.out").read_text().strip() == "feat-h"


def test_the_primary_checkout_itself_is_left_alone(primary, tmp_path):
    r = _prepare(cwd=primary, env=_hook_env(tmp_path, "touch hook.out"))
    assert r.returncode == 0, r.stderr
    assert "is the primary checkout" in r.stderr
    assert not (primary / "hook.out").exists()


def test_a_linked_worktree_named_as_the_primary_is_refused(primary, outside, tmp_path):
    sibling = tmp_path / "sibling"
    _git(primary, "worktree", "add", "-q", "--detach", str(sibling))
    r = _prepare("--primary", str(sibling), cwd=outside, env=_hook_env(tmp_path, "touch hook.out"))
    assert r.returncode == 2
    assert "linked worktree" in r.stderr
    assert not (outside / "hook.out").exists()
