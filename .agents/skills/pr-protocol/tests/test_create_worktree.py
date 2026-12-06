"""create-worktree.sh: a slug from the name, a new branch from fresh origin/main or an existing one, then prepared."""
from __future__ import annotations

import os
import subprocess
from pathlib import Path

import pytest

SCRIPT = Path(__file__).resolve().parents[1] / "scripts" / "create-worktree.sh"


def _git(cwd: Path, *args: str) -> str:
    return subprocess.run(
        ["git", *args], cwd=cwd, env=os.environ.copy(), check=True,
        capture_output=True, text=True,
    ).stdout.strip()


@pytest.fixture
def primary(tmp_path: Path) -> Path:
    origin = tmp_path / "origin.git"
    subprocess.run(["git", "init", "-q", "--bare", str(origin)], check=True)
    main = tmp_path / "main"
    main.mkdir()
    _git(main, "init", "-q", "-b", "main")
    _git(main, "config", "user.email", "t@t")
    _git(main, "config", "user.name", "t")
    (main / "f").write_text("x")
    _git(main, "add", "f")
    _git(main, "commit", "-qm", "init")
    _git(main, "remote", "add", "origin", str(origin))
    _git(main, "push", "-q", "origin", "main")
    return main


@pytest.fixture
def env() -> dict[str, str]:
    return dict(os.environ)


def _run(primary: Path, env: dict[str, str], *args: str) -> subprocess.CompletedProcess:
    return subprocess.run(
        [str(SCRIPT), *args, "--repo", str(primary)], env=env,
        capture_output=True, text=True,
    )


def test_branch_worktree_is_cut_from_origin_main(primary, env):
    _git(primary, "commit", "-q", "--allow-empty", "-m", "local only")
    r = _run(primary, env, "feat-a")
    dest = primary / ".claude" / "worktrees" / "feat-a"
    assert r.returncode == 0, r.stderr
    assert r.stdout.strip().splitlines()[-1] == str(dest)
    assert _git(dest, "rev-parse", "--abbrev-ref", "HEAD") == "feat-a"
    assert _git(dest, "rev-parse", "HEAD") == _git(primary, "rev-parse", "origin/main")


def test_the_base_is_the_configured_base_branch_as_fetched_now(primary, env, tmp_path):
    other = tmp_path / "other"
    _git(tmp_path, "clone", "-q", "-b", "main", _git(primary, "remote", "get-url", "origin"), str(other))
    _git(other, "-c", "user.email=t@t", "-c", "user.name=t", "commit", "-q", "--allow-empty", "-m", "trunk only")
    _git(other, "push", "-q", "origin", "HEAD:trunk")
    config = tmp_path / "trunk.aos-pr-skills.env"
    config.write_text(Path(env["AOS_PR_SKILLS_ENV"]).read_text() + 'AOS_BASE_BRANCH="trunk"\n')
    r = _run(primary, {**env, "AOS_PR_SKILLS_ENV": str(config)}, "on-trunk")
    assert r.returncode == 0, r.stderr
    dest = primary / ".claude" / "worktrees" / "on-trunk"
    assert _git(dest, "rev-parse", "HEAD") == _git(other, "rev-parse", "HEAD")


def test_detach_makes_a_branchless_tree_at_the_base(primary, env):
    sha = _git(primary, "rev-parse", "HEAD")
    r = _run(primary, env, "rev-1", "--detach", "--base", sha)
    dest = primary / ".claude" / "worktrees" / "rev-1"
    assert r.returncode == 0, r.stderr
    assert _git(dest, "rev-parse", "--abbrev-ref", "HEAD") == "HEAD"
    assert _git(dest, "rev-parse", "HEAD") == sha


def test_called_from_inside_a_worktree_still_lands_under_the_primary(primary, env):
    assert _run(primary, env, "first").returncode == 0
    inner = primary / ".claude" / "worktrees" / "first"
    r = _run(inner, env, "second")
    assert r.returncode == 0, r.stderr
    assert (primary / ".claude" / "worktrees" / "second").is_dir()
    assert not (inner / ".claude").exists()


@pytest.mark.parametrize("args", [
    ["/"], ["--"], [], ["x", "y"], ["x", "--bogus"], ["x", "--detach", "--branch", "b"],
    ["x", "--base", "no-such-ref"], ["x", "--branch", "bad..name"],
])
def test_bad_usage_exits_2_and_creates_nothing(primary, env, args):
    r = _run(primary, env, *args)
    assert r.returncode == 2, r.stderr
    assert not (primary / ".claude" / "worktrees").exists()


def test_an_existing_path_is_refused(primary, env):
    assert _run(primary, env, "dup").returncode == 0
    assert _run(primary, env, "dup").returncode == 2


def test_a_name_with_a_slash_is_the_branch_and_its_slug_the_directory(primary, env):
    r = _run(primary, env, "PR/Foo_Bar")
    dest = primary / ".claude" / "worktrees" / "pr-foo-bar"
    assert r.returncode == 0, r.stderr
    assert r.stdout.strip().splitlines()[-1] == str(dest)
    assert _git(dest, "rev-parse", "--abbrev-ref", "HEAD") == "PR/Foo_Bar"


def test_an_existing_local_branch_is_checked_out(primary, env):
    _git(primary, "commit", "-q", "--allow-empty", "-m", "on taken")
    _git(primary, "branch", "taken")
    _git(primary, "reset", "-q", "--hard", "HEAD~1")
    r = _run(primary, env, "other", "--branch", "taken")
    dest = primary / ".claude" / "worktrees" / "other"
    assert r.returncode == 0, r.stderr
    assert _git(dest, "rev-parse", "--abbrev-ref", "HEAD") == "taken"
    assert _git(dest, "rev-parse", "HEAD") == _git(primary, "rev-parse", "taken")


def test_an_existing_local_branch_with_a_base_is_refused(primary, env):
    _git(primary, "branch", "taken")
    r = _run(primary, env, "taken", "--base", "HEAD")
    assert r.returncode == 2
    assert "would be ignored" in r.stderr
    assert not (primary / ".claude" / "worktrees" / "taken").exists()


def test_a_branch_only_on_origin_gets_a_local_branch_that_tracks_it(primary, env, tmp_path):
    other = tmp_path / "other"
    _git(tmp_path, "clone", "-q", "-b", "main", _git(primary, "remote", "get-url", "origin"), str(other))
    _git(other, "-c", "user.email=t@t", "-c", "user.name=t", "commit", "-q", "--allow-empty", "-m", "pushed")
    _git(other, "push", "-q", "origin", "HEAD:pr/claimed")
    assert _run(primary, env, "again", "--branch", "pr/claimed", "--base", "HEAD").returncode == 2
    r = _run(primary, env, "pr/claimed")
    dest = primary / ".claude" / "worktrees" / "pr-claimed"
    assert r.returncode == 0, r.stderr
    assert _git(dest, "rev-parse", "HEAD") == _git(other, "rev-parse", "HEAD")
    assert _git(dest, "rev-parse", "--abbrev-ref", "pr/claimed@{u}") == "origin/pr/claimed"


def test_new_branch_tracks_nothing(primary, env):
    assert _run(primary, env, "solo").returncode == 0
    dest = primary / ".claude" / "worktrees" / "solo"
    r = subprocess.run(["git", "rev-parse", "--abbrev-ref", "solo@{u}"], cwd=dest, capture_output=True)
    assert r.returncode != 0


def test_tree_starts_from_origin_main_as_fetched_now(primary, env, tmp_path):
    other = tmp_path / "other"
    _git(tmp_path, "clone", "-q", "-b", "main", _git(primary, "remote", "get-url", "origin"), str(other))
    _git(other, "config", "user.email", "t@t")
    _git(other, "config", "user.name", "t")
    _git(other, "commit", "-q", "--allow-empty", "-m", "landed elsewhere")
    _git(other, "push", "-q", "origin", "main")
    assert _run(primary, env, "fresh").returncode == 0
    dest = primary / ".claude" / "worktrees" / "fresh"
    assert _git(dest, "rev-parse", "HEAD") == _git(other, "rev-parse", "HEAD")


def test_failed_fetch_warns_and_still_creates(primary, env):
    _git(primary, "remote", "set-url", "origin", "/nonexistent")
    r = _run(primary, env, "offline")
    assert r.returncode == 0, r.stderr
    assert "fetch failed" in r.stderr


def test_a_failing_worktree_hook_exits_1_and_keeps_the_tree(primary, env, tmp_path):
    config = tmp_path / "hook.aos-pr-skills.env"
    config.write_text(Path(env["AOS_PR_SKILLS_ENV"]).read_text() + 'AOS_WORKTREE_HOOK="exit 1"\n')
    r = _run(primary, {**env, "AOS_PR_SKILLS_ENV": str(config)}, "badhook")
    dest = primary / ".claude" / "worktrees" / "badhook"
    assert r.returncode == 1, r.stderr
    assert "AOS_WORKTREE_HOOK failed" in r.stderr
    assert f"git worktree remove --force {dest}" in r.stderr
    assert "prepare-worktree.sh" in r.stderr
    assert dest.is_dir()
    assert r.stdout == ""


def test_relative_base_resolves_where_the_caller_stands(primary, env):
    assert _run(primary, env, "first").returncode == 0
    inner = primary / ".claude" / "worktrees" / "first"
    _git(inner, "-c", "user.email=t@t", "-c", "user.name=t", "commit", "-q", "--allow-empty", "-m", "inner")
    r = _run(inner, env, "rev-2", "--detach", "--base", "HEAD")
    assert r.returncode == 0, r.stderr
    assert _git(primary / ".claude" / "worktrees" / "rev-2", "rev-parse", "HEAD") == _git(inner, "rev-parse", "HEAD")


def _push_from_clone(primary: Path, tmp_path: Path, branch: str) -> str:
    other = tmp_path / "other"
    _git(tmp_path, "clone", "-q", "-b", "main", _git(primary, "remote", "get-url", "origin"), str(other))
    _git(other, "-c", "user.email=t@t", "-c", "user.name=t", "commit", "-q", "--allow-empty", "-m", "pushed")
    _git(other, "push", "-q", "origin", f"HEAD:{branch}")
    return _git(other, "rev-parse", "HEAD")


def test_offline_with_a_fetched_origin_branch_tracks_it_and_warns(primary, env, tmp_path):
    sha = _push_from_clone(primary, tmp_path, "pr/claimed")
    _git(primary, "fetch", "-q", "origin", "pr/claimed")
    _git(primary, "remote", "set-url", "origin", "/nonexistent")
    r = _run(primary, env, "pr/claimed")
    dest = primary / ".claude" / "worktrees" / "pr-claimed"
    assert r.returncode == 0, r.stderr
    assert "cannot reach origin" in r.stderr
    assert _git(dest, "rev-parse", "HEAD") == sha
    assert _git(dest, "rev-parse", "--abbrev-ref", "pr/claimed@{u}") == "origin/pr/claimed"


def test_offline_with_no_origin_branch_warns_that_the_new_branch_may_not_push(primary, env):
    _git(primary, "remote", "set-url", "origin", "/nonexistent")
    r = _run(primary, env, "pr/maybe")
    assert r.returncode == 0, r.stderr
    assert "cannot reach origin" in r.stderr
    assert "pr/maybe" in r.stderr


def test_a_branch_origin_deleted_is_cut_fresh_not_from_its_stale_remote_ref(primary, env, tmp_path):
    stale = _push_from_clone(primary, tmp_path, "pr/gone")
    _git(primary, "fetch", "-q", "origin", "pr/gone")
    _git(primary, "--git-dir", _git(primary, "remote", "get-url", "origin"), "branch", "-q", "-D", "pr/gone")
    assert _git(primary, "rev-parse", "refs/remotes/origin/pr/gone") == stale
    r = _run(primary, env, "pr/gone")
    dest = primary / ".claude" / "worktrees" / "pr-gone"
    assert r.returncode == 0, r.stderr
    assert "cannot reach origin" not in r.stderr
    assert _git(dest, "rev-parse", "HEAD") == _git(primary, "rev-parse", "origin/main") != stale


def test_online_a_new_branch_cut_gives_no_origin_warning(primary, env):
    r = _run(primary, env, "brand-new")
    assert r.returncode == 0, r.stderr
    assert "cannot reach origin" not in r.stderr


def test_under_t3_a_new_tree_takes_the_done_mark_off_the_thread_title(primary, env, tmp_path):
    bin_dir = tmp_path / "bin"
    bin_dir.mkdir()
    (bin_dir / "t3").write_text('#!/bin/sh\necho \'{"thread": {"threadId": "t-1", "title": "✅ Old work"}}\'\n')
    (bin_dir / "t3").chmod(0o755)
    r = _run(primary, {**env, "PATH": f"{bin_dir}:{env['PATH']}", "T3CODE_THREAD_ID": "t-1"}, "next-work")
    assert r.returncode == 0, r.stderr
    assert "T3|rename|t-1|Old work" in r.stderr.splitlines()
    assert r.stdout.strip().splitlines()[-1] == str(primary / ".claude" / "worktrees" / "next-work")
