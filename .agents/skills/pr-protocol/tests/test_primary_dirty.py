"""primary-dirty.sh: one line that names the primary checkout's uncommitted files, or its wrong branch."""
from __future__ import annotations

import os
import subprocess
from pathlib import Path

import pytest

SCRIPT = Path(__file__).resolve().parents[1] / "scripts" / "primary-dirty.sh"


def git(cwd: Path, *args: str) -> str:
    return subprocess.run(["git", "-C", str(cwd), *args], check=True, capture_output=True, text=True).stdout


@pytest.fixture
def repo(tmp_path: Path):
    """A primary checkout on `main` with an `origin`, and a second clone that pushes to it."""
    origin = tmp_path / "origin.git"
    subprocess.run(["git", "init", "-q", "--bare", "-b", "main", str(origin)], check=True)
    primary = tmp_path / "primary"
    subprocess.run(["git", "clone", "-q", str(origin), str(primary)], check=True, capture_output=True)
    for d in (primary,):
        git(d, "config", "user.email", "t@example.test")
        git(d, "config", "user.name", "t")
    (primary / "a.txt").write_text("one\n")
    (primary / "b.txt").write_text("bee\n")
    git(primary, "add", ".")
    git(primary, "commit", "-q", "-m", "first")
    git(primary, "push", "-q", "origin", "main")
    return primary


def run(cwd: Path, *args: str, **env: str) -> subprocess.CompletedProcess:
    return subprocess.run([str(SCRIPT), *args], capture_output=True, text=True, cwd=cwd,
                          env={**os.environ, **env}, timeout=30)  # fmt: skip


def fields(line: str) -> list[str]:
    return line.rstrip("\n").split("|")


def test_a_clean_primary_on_main_prints_nothing(repo):
    r = run(repo)
    assert (r.returncode, r.stdout, r.stderr) == (0, "", "")


def test_the_read_never_writes_the_index(repo):
    # A stale stat (same content, older mtime) makes a plain `git status` refresh and rewrite the index, under
    # index.lock: a race with T3's `git pull --ff-only` there. --no-optional-locks keeps the index as it is.
    os.utime(repo / "a.txt", (1_000_000_000, 1_000_000_000))
    before = (repo / ".git" / "index").stat().st_mtime_ns
    assert run(repo).returncode == 0
    assert (repo / ".git" / "index").stat().st_mtime_ns == before


def test_an_edit_and_a_new_file_are_named_and_not_on_main(repo):
    (repo / "a.txt").write_text("local work\n")
    (repo / "new.md").write_text("draft\n")
    r = run(repo)
    assert r.returncode == 1
    assert fields(r.stdout) == ["PRIMARY", "DIRTY", str(repo), "branch=main", "files=2", "matches=no", "a.txt,new.md"]


def test_a_pull_that_wrote_the_files_but_left_head_reads_as_already_on_main(repo, tmp_path):
    # Another clone lands a change on origin/main; the primary fetches it.
    other = tmp_path / "other"
    subprocess.run(["git", "clone", "-q", str(tmp_path / "origin.git"), str(other)], check=True, capture_output=True)
    git(other, "config", "user.email", "t@example.test")
    git(other, "config", "user.name", "t")
    (other / "a.txt").write_text("two\n")
    git(other, "rm", "-q", "b.txt")
    (other / "c.txt").write_text("sea\n")
    git(other, "add", ".")
    git(other, "commit", "-q", "-m", "second")
    git(other, "push", "-q", "origin", "main")
    git(repo, "fetch", "-q", "origin")
    head = git(repo, "rev-parse", "HEAD")
    # The working tree takes origin/main's files; HEAD stays (the failed fast-forward of issue #3799).
    (repo / "a.txt").write_text("two\n")
    (repo / "b.txt").unlink()
    (repo / "c.txt").write_text("sea\n")
    assert git(repo, "rev-parse", "HEAD") == head
    r = run(repo)
    assert r.returncode == 1
    f = fields(r.stdout)
    assert f[4:6] == ["files=3", "matches=origin/main"]
    assert sorted(f[6].split(",")) == ["a.txt", "b.txt", "c.txt"]


def test_a_staged_rename_names_its_source_and_its_target(repo):
    git(repo, "mv", "a.txt", "z.txt")  # porcelain -z: `R  z.txt\0a.txt\0`
    f = fields(run(repo).stdout)
    assert f[4:6] == ["files=2", "matches=no"] and sorted(f[6].split(",")) == ["a.txt", "z.txt"]


def test_a_path_that_shows_twice_is_named_once(repo):
    git(repo, "rm", "-q", "--cached", "b.txt")  # a staged delete of a file still on disk: also untracked
    f = fields(run(repo).stdout)
    assert f[4:7] == ["files=1", "matches=origin/main", "b.txt"]


def test_one_change_off_main_makes_the_whole_set_no(repo):
    git(repo, "rm", "-q", "--cached", "b.txt")  # b.txt alone: its content is on origin/main
    (repo / "c.txt").write_text("not on origin/main\n")
    r = run(repo)
    assert r.returncode == 1 and fields(r.stdout)[5] == "matches=no"


def test_another_branch_is_a_finding_with_no_file(repo):
    git(repo, "checkout", "-q", "-b", "pr-123")
    r = run(repo)
    assert r.returncode == 1
    assert fields(r.stdout)[3:6] == ["branch=pr-123", "files=0", "matches=no"]


def test_a_detached_head_names_its_sha(repo):
    git(repo, "checkout", "-q", "--detach")
    sha = git(repo, "rev-parse", "--short", "HEAD").strip()
    assert fields(run(repo).stdout)[3] == f"branch=detached@{sha}"


def test_the_line_names_at_most_max_paths_and_counts_the_rest(repo):
    for i in range(5):
        (repo / f"n{i}.txt").write_text("x\n")
    f = fields(run(repo, "--max", "2").stdout)
    assert f[4] == "files=5" and f[6] == "n0.txt,n1.txt,+3 more"
    assert fields(run(repo, "--max", "0").stdout)[6] == "+5 more"


def test_a_file_deleted_here_that_origin_main_still_holds_is_not_on_main(repo):
    (repo / "b.txt").unlink()
    r = run(repo)
    assert r.returncode == 1
    assert fields(r.stdout)[4:7] == ["files=1", "matches=no", "b.txt"]


def test_a_worktree_reads_its_primary_not_itself(repo, tmp_path):
    tree = tmp_path / "tree"
    git(repo, "worktree", "add", "-q", "--detach", str(tree))
    (tree / "a.txt").write_text("the tree's own work\n")
    assert run(tree).stdout == ""
    (repo / "a.txt").write_text("in the primary\n")
    assert fields(run(tree).stdout)[2] == str(repo)


def test_aos_primary_names_the_checkout(repo, tmp_path):
    (repo / "x.txt").write_text("x\n")
    assert fields(run(tmp_path, AOS_PRIMARY=str(repo)).stdout)[2] == str(repo)


def test_a_bad_argument_is_an_error_line(repo):
    r = run(repo, "--max", "many")
    assert r.returncode == 2 and r.stdout.startswith("PRIMARY|ERROR|")


# AOS_PRIMARY_LINK_CHECK (#62): a consumer command that finds primary node_modules links into a worktree.
def test_an_unset_link_check_changes_nothing(repo):
    r = run(repo, AOS_PRIMARY_LINK_CHECK="")
    assert (r.returncode, r.stdout) == (0, "")


def test_a_passing_link_check_on_a_clean_primary_prints_nothing(repo):
    r = run(repo, AOS_PRIMARY_LINK_CHECK="exit 0")
    assert (r.returncode, r.stdout) == (0, "")


def test_a_failing_link_check_is_a_finding_on_a_clean_primary(repo):
    # git status is clean: the damage shows only through the check.
    check = 'echo 3; echo "fix: run just relink-primary | then pnpm install"; exit 1'
    r = run(repo, AOS_PRIMARY_LINK_CHECK=check)
    assert r.returncode == 1
    assert r.stdout == "PRIMARY|NODE_MODULES|3 link(s) into a worktree|fix=fix: run just relink-primary / then pnpm install\n"


def test_the_link_check_runs_in_the_primary_with_aos_primary_set(repo, tmp_path):
    tree = tmp_path / "tree"
    git(repo, "worktree", "add", "-q", "--detach", str(tree))
    check = 'echo 1; echo "$PWD $AOS_PRIMARY"; exit 1'
    assert run(tree, AOS_PRIMARY_LINK_CHECK=check).stdout.endswith(f"|fix={repo} {repo}\n")


def test_a_link_check_with_no_count_reads_unknown(repo):
    r = run(repo, AOS_PRIMARY_LINK_CHECK="echo relink the primary; exit 1")
    assert r.stdout == "PRIMARY|NODE_MODULES|? link(s) into a worktree|fix=relink the primary\n"
    assert run(repo, AOS_PRIMARY_LINK_CHECK="exit 1").stdout.endswith("|fix=none\n")


def test_a_dirty_primary_with_bad_links_prints_both_lines_dirty_first(repo):
    (repo / "a.txt").write_text("local work\n")
    r = run(repo, AOS_PRIMARY_LINK_CHECK="echo 2; echo relink; exit 1")
    lines = r.stdout.splitlines()
    assert r.returncode == 1 and len(lines) == 2
    assert lines[0].startswith("PRIMARY|DIRTY|") and lines[1] == "PRIMARY|NODE_MODULES|2 link(s) into a worktree|fix=relink"


def test_a_broken_link_check_is_an_error_line(repo):
    r = run(repo, AOS_PRIMARY_LINK_CHECK="echo 'no | jq'; exit 127")
    assert (r.returncode, r.stdout) == (2, "PRIMARY|ERROR|AOS_PRIMARY_LINK_CHECK exited 127: no / jq\n")
