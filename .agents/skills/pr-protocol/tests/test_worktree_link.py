"""worktree-link.sh: symlinks in a tree to the primary's untracked top-level files that match a pattern."""
from __future__ import annotations

import os
import subprocess
from pathlib import Path

import pytest

LINK = Path(__file__).resolve().parents[1] / "scripts" / "worktree-link.sh"
PATTERNS = ["CLAUDE.local.md", ".env", ".env.*", "*.env"]


def _git(cwd: Path, *args: str) -> str:
    return subprocess.run(["git", *args], cwd=cwd, check=True, capture_output=True, text=True).stdout.strip()


@pytest.fixture
def primary(tmp_path: Path) -> Path:
    main = tmp_path / "main"
    main.mkdir()
    _git(main, "init", "-q", "-b", "main")
    (main / ".gitignore").write_text("/CLAUDE.local.md\n*.env\n.env.*\n!.env.example\n!tracked.env\n/dir.env/\n")
    (main / ".env.example").write_text("TRACKED=1\n")
    (main / "tracked.env").write_text("TRACKED=1\n")
    _git(main, "add", ".")
    _git(main, "-c", "user.email=t@t", "-c", "user.name=t", "commit", "-qm", "init")
    for name in ["CLAUDE.local.md", ".env", ".env.test", ".cf-staging.env", "plain.env"]:
        (main / name).write_text(f"{name}\n")
    (main / "dir.env").mkdir()
    return main


def _tree(primary: Path, path: Path) -> Path:
    _git(primary, "worktree", "add", "-q", "--detach", str(path))
    return path


def _link(cwd: Path, *patterns: str, env: dict[str, str] | None = None) -> subprocess.CompletedProcess:
    return subprocess.run([str(LINK), *patterns], cwd=cwd, env=env, capture_output=True, text=True, timeout=60)


@pytest.mark.parametrize("where", ["outside", "inside"])
def test_every_untracked_match_is_linked_into_any_tree(primary, tmp_path, where):
    path = tmp_path / "t3" / "abc" if where == "outside" else primary / ".claude" / "worktrees" / "feat"
    tree = _tree(primary, path)
    r = _link(tree, *PATTERNS)
    assert r.returncode == 0, r.stderr
    for name in ["CLAUDE.local.md", ".env", ".env.test", ".cf-staging.env", "plain.env"]:
        link = tree / name
        assert link.is_symlink() and os.readlink(link) == str(primary / name), name
    assert _git(tree, "status", "--porcelain") == ""


def test_tracked_files_and_directories_are_skipped(primary, tmp_path):
    tree = _tree(primary, tmp_path / "t")
    (tree / ".env.example").unlink()
    (tree / "tracked.env").unlink()
    assert _link(tree, *PATTERNS).returncode == 0
    assert not (tree / ".env.example").exists() and not (tree / ".env.example").is_symlink()
    assert not (tree / "tracked.env").is_symlink()
    assert not (tree / "dir.env").exists()


def test_nothing_already_in_the_tree_is_replaced(primary, tmp_path):
    tree = _tree(primary, tmp_path / "t")
    (tree / ".env").write_text("MINE=1\n")
    (tree / "CLAUDE.local.md").symlink_to(tmp_path / "gone")
    assert _link(tree, *PATTERNS).returncode == 0
    assert (tree / ".env").read_text() == "MINE=1\n"
    assert os.readlink(tree / "CLAUDE.local.md") == str(tmp_path / "gone")
    assert (tree / ".env.test").is_symlink()


def test_the_env_names_the_primary_and_the_tree(primary, tmp_path):
    tree = _tree(primary, tmp_path / "t")
    env = {**os.environ, "AOS_PRIMARY": str(primary), "AOS_WORKTREE": str(tree)}
    assert _link(tmp_path, ".env", env=env).returncode == 0
    assert (tree / ".env").is_symlink()


def test_the_primary_itself_gets_nothing(primary):
    assert _link(primary, *PATTERNS).returncode == 0
    assert not (primary / ".env").is_symlink()


@pytest.mark.parametrize("args", [[], ["sub/x.env"]])
def test_bad_usage_exits_2(primary, tmp_path, args):
    tree = _tree(primary, tmp_path / "t")
    assert _link(tree, *args).returncode == 2
    assert not any(p.is_symlink() for p in tree.iterdir())


def test_outside_a_checkout_exits_2(tmp_path):
    assert _link(tmp_path, ".env").returncode == 2
