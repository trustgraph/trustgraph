"""`resolution-verify.sh`: what an author's conflict-resolution merge changed beyond git's own merge."""
from __future__ import annotations

import os
import shutil
import subprocess
from pathlib import Path

import pytest

SKILL = Path(__file__).resolve().parents[1]
SCRIPT = SKILL / "scripts" / "resolution-verify.sh"

TABLE = "docs/table.md"
ROWS = "| File | Trips on |\n| :--- | :--- |\n| `a.py` | a |\n| `b.py` | b |\n"


class Repo:
    def __init__(self, path: Path):
        self.path = path
        path.mkdir()
        self.git("init", "-q", "-b", "main")
        self.git("config", "user.email", "t@t")
        self.git("config", "user.name", "t")

    def git(self, *a) -> str:
        return subprocess.run(["git", *a], cwd=self.path, check=True,
                              capture_output=True, text=True).stdout.strip()

    def write(self, rel: str, text: str):
        p = self.path / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text)
        self.git("add", rel)

    def commit(self, msg: str) -> str:
        self.git("commit", "-qm", msg)
        return self.git("rev-parse", "HEAD")

    def merge_by_hand(self, other: str, files: dict[str, str], msg="resolve") -> str:
        # A merge commit whose tree is exactly what the author says it is —
        # the shape a conflict resolution has whatever git would have made.
        subprocess.run(["git", "merge", "--no-commit", "--no-ff", other], cwd=self.path,
                       capture_output=True, text=True)
        for rel, text in files.items():
            self.write(rel, text)
        self.git("commit", "-qm", msg)
        return self.git("rev-parse", "HEAD")


@pytest.fixture
def repo(tmp_path):
    r = Repo(tmp_path / "repo")
    r.write(TABLE, ROWS)
    r.write("x.py", "x = 1\n\n\n\n\n\n\n\n\n\nz = 1\n")
    r.write("y.py", "y = 1\n")
    r.commit("base")
    r.git("checkout", "-qb", "pr")
    # The PR: a new row, and an edit at the top of x.py.
    r.write(TABLE, ROWS + "| `p.py` | p |\n")
    r.write("x.py", "x = 2\n\n\n\n\n\n\n\n\n\nz = 1\n")
    r.signoff = r.commit("pr work")
    r.git("checkout", "-q", "main")
    # main: another row on the same table edge, an edit at the bottom of
    # x.py (auto-mergeable), and an edit to y.py the PR never touched.
    r.write(TABLE, ROWS + "| `m.py` | m |\n")
    r.write("x.py", "x = 1\n\n\n\n\n\n\n\n\n\nz = 2\n")
    r.write("y.py", "y = 2\n")
    r.main = r.commit("main moved")
    r.git("checkout", "-q", "pr")
    return r


def run(repo, *args, env_extra=None):
    env = dict(os.environ, **(env_extra or {}))
    proc = subprocess.run([str(SCRIPT), *args], cwd=repo.path, capture_output=True,
                          text=True, env=env)
    return proc, proc.stdout + proc.stderr


def _result(out):
    lines = [ln for ln in out.splitlines() if ln.startswith("RESULT:")]
    assert lines, out
    return lines[-1]


UNION = ROWS + "| `m.py` | m |\n| `p.py` | p |\n"
X_BOTH = "x = 2\n\n\n\n\n\n\n\n\n\nz = 2\n"


def test_a_union_of_both_sides_rows_is_clean(repo):
    merged = repo.merge_by_hand("main", {TABLE: UNION, "x.py": X_BOTH, "y.py": "y = 2\n"})
    proc, out = run(repo, repo.signoff, merged, "--base", "main")
    assert proc.returncode == 0, out
    assert _result(out).startswith("RESULT: CLEAN"), out
    assert f"CONFLICTS: {TABLE}" in out, out


def test_a_conflicted_file_taken_from_one_side_needs_a_read(repo):
    # The PR's side whole: main's row is gone, and `diff-tree --cc` shows
    # nothing for it because the result matches a parent.
    merged = repo.merge_by_hand("main", {TABLE: ROWS + "| `p.py` | p |\n",
                                         "x.py": X_BOTH, "y.py": "y = 2\n"})
    cc = repo.git("diff-tree", "--cc", "--name-only", merged).splitlines()[1:]
    assert TABLE not in cc, cc
    proc, out = run(repo, repo.signoff, merged, "--base", "main")
    assert proc.returncode == 0, out
    assert _result(out).startswith("RESULT: READ 1 path(s): " + TABLE), out


def test_a_hand_edit_outside_the_conflict_needs_a_read_even_when_cc_hides_it(repo):
    # y.py never conflicted; the resolution quietly reverted main's edit to
    # it. Its result equals the first parent, so --cc lists nothing — the
    # replay against git's own merge is what catches it.
    merged = repo.merge_by_hand("main", {TABLE: UNION, "x.py": X_BOTH, "y.py": "y = 1\n"})
    cc = repo.git("diff-tree", "--cc", "--name-only", merged).splitlines()[1:]
    assert "y.py" not in cc, cc
    proc, out = run(repo, repo.signoff, merged, "--base", "main")
    assert proc.returncode == 0, out
    assert _result(out).startswith("RESULT: READ 1 path(s): y.py"), out
    assert "EXTRA: y.py" in out, out


def test_the_read_file_carries_both_diffs_for_every_read_path(repo, tmp_path):
    merged = repo.merge_by_hand("main", {TABLE: ROWS + "| `p.py` | p |\n",
                                         "x.py": X_BOTH, "y.py": "y = 2\n"})
    out_file = tmp_path / "read.diff"
    proc, out = run(repo, repo.signoff, merged, "--base", "main", "--out", str(out_file))
    assert proc.returncode == 0, out
    text = out_file.read_text()
    assert f"### {TABLE}" in text and "reviewed" in text and "over main" in text, text
    assert "+| `p.py` | p |" in text, text
    assert f"DIFF: {out_file}" in out, out


def test_gits_own_merge_is_clean_with_no_paths(repo):
    # The bring-forward shape: the PR leaves the table alone, git merges.
    repo.write(TABLE, ROWS)
    signoff = repo.commit("pr keeps the table")
    repo.git("merge", "-q", "--no-ff", "-m", "bring-forward", "main")
    merged = repo.git("rev-parse", "HEAD")
    proc, out = run(repo, signoff, merged, "--base", "main")
    assert proc.returncode == 0, out
    assert _result(out).startswith("RESULT: CLEAN 0 path(s)"), out


def test_a_merged_head_not_on_the_signoff_head_is_a_stop(repo):
    repo.write("x.py", "x = 3\n")
    pushed = repo.commit("a real push")
    merged = repo.merge_by_hand("main", {TABLE: UNION, "x.py": X_BOTH, "y.py": "y = 2\n"})
    proc, out = run(repo, repo.signoff, merged, "--base", "main")
    assert proc.returncode == 1, out
    assert _result(out).startswith("RESULT: STOP"), out
    assert pushed[:8] in out, out


def test_a_second_parent_off_the_base_is_a_stop(repo):
    repo.git("checkout", "-qb", "elsewhere", "main")
    repo.write("y.py", "y = 9\n")
    repo.commit("not main")
    repo.git("checkout", "-q", "pr")
    merged = repo.merge_by_hand("elsewhere", {TABLE: UNION, "x.py": X_BOTH, "y.py": "y = 9\n"})
    proc, out = run(repo, repo.signoff, merged, "--base", "main")
    assert proc.returncode == 1, out
    assert "not on main" in _result(out), out


def test_an_unresolvable_sha_is_instrument(repo):
    proc, out = run(repo, repo.signoff, "f" * 40, "--base", "main")
    assert proc.returncode == 2, out
    assert _result(out).startswith("RESULT: INSTRUMENT"), out


# ── --scope: which paths conflict when the forge refused to merge ───────────

def test_scope_an_additive_conflict_is_the_authors(repo):
    proc, out = run(repo, "--scope", repo.signoff, "--base", "main")
    assert proc.returncode == 0, out
    assert _result(out) == f"RESULT: AUTHOR {TABLE}", out


def test_scope_a_conflict_in_a_code_file_is_the_authors(repo):
    repo.write("x.py", "x = 2\n\n\n\n\n\n\n\n\n\nz = 3\n")
    head = repo.commit("pr edits the bottom too")
    proc, out = run(repo, "--scope", head, "--base", "main")
    assert proc.returncode == 0, out
    assert _result(out) == f"RESULT: AUTHOR {TABLE} x.py", out
    assert f"CONFLICTS: {TABLE} x.py" in out, out


def test_scope_no_conflict_is_none(repo):
    repo.git("checkout", "-q", "main")
    head = repo.git("rev-parse", "HEAD")
    proc, out = run(repo, "--scope", head, "--base", "main")
    assert proc.returncode == 0, out
    assert _result(out) == "RESULT: NONE", out


# ── the base is named, never assumed ────────────────────────────────────────

def test_verify_without_a_base_refuses(repo):
    merged = repo.merge_by_hand("main", {TABLE: UNION, "x.py": X_BOTH, "y.py": "y = 2\n"})
    proc, out = run(repo, repo.signoff, merged)
    assert proc.returncode == 2, out
    assert _result(out).startswith("RESULT: INSTRUMENT"), out
    assert "--base" in out, out


def test_scope_without_a_base_refuses(repo):
    proc, out = run(repo, "--scope", repo.signoff)
    assert proc.returncode == 2, out
    assert _result(out).startswith("RESULT: INSTRUMENT"), out
    assert "--base" in out, out


# ── a path git would C-quote (#1591 item 2) ─────────────────────────────────

ODD = "tâble é.md"  # non-ASCII and a space: `--name-only` without -z prints "t\303\242ble \303\251.md"


@pytest.fixture
def odd_repo(tmp_path):
    r = Repo(tmp_path / "odd")
    r.write(ODD, ROWS)
    r.commit("base")
    r.git("checkout", "-qb", "pr")
    r.write(ODD, ROWS + "| `p.py` | p |\n")
    r.signoff = r.commit("pr row")
    r.git("checkout", "-q", "main")
    r.write(ODD, ROWS + "| `m.py` | m |\n")
    r.commit("main row")
    r.git("checkout", "-q", "pr")
    return r


def test_a_non_ascii_path_taken_whole_from_one_side_needs_a_read(odd_repo):
    # Read C-quoted, the path names no file: both hunk sets come back empty, and the
    # discarded main row reads as SAME, so the verify says CLEAN.
    merged = odd_repo.merge_by_hand("main", {ODD: ROWS + "| `p.py` | p |\n"})
    proc, out = run(odd_repo, odd_repo.signoff, merged, "--base", "main")
    assert proc.returncode == 0, out
    assert _result(out).startswith(f"RESULT: READ 1 path(s): {ODD}"), out
    assert f"CONFLICTS: {ODD}" in out, out
    assert "\\303" not in out, out


def test_a_non_ascii_path_resolved_to_both_rows_is_clean(odd_repo):
    merged = odd_repo.merge_by_hand("main", {ODD: UNION})
    proc, out = run(odd_repo, odd_repo.signoff, merged, "--base", "main")
    assert proc.returncode == 0, out
    assert _result(out).startswith("RESULT: CLEAN 1 path(s)"), out
    assert f"PATH: {ODD}  SAME" in out, out


def test_scope_names_a_non_ascii_conflict_unquoted(odd_repo):
    proc, out = run(odd_repo, "--scope", odd_repo.signoff, "--base", "main")
    assert proc.returncode == 0, out
    assert _result(out) == f"RESULT: AUTHOR {ODD}", out


def test_a_glob_character_in_a_path_is_a_literal_pathspec(tmp_path):
    # As a glob, `[t].md` also matches `t.md`: its hand edit would join the
    # table's hunks and turn a SAME resolution into a READ.
    r = Repo(tmp_path / "glob")
    r.write("[t].md", ROWS)
    r.write("t.md", "a\n")
    r.commit("base")
    r.git("checkout", "-qb", "pr")
    r.write("[t].md", ROWS + "| `p.py` | p |\n")
    signoff = r.commit("pr row")
    r.git("checkout", "-q", "main")
    r.write("[t].md", ROWS + "| `m.py` | m |\n")
    r.commit("main row")
    r.git("checkout", "-q", "pr")
    merged = r.merge_by_hand("main", {"[t].md": UNION, "t.md": "hand\n"})
    proc, out = run(r, signoff, merged, "--base", "main")
    assert proc.returncode == 0, out
    assert "PATH: [t].md  SAME" in out, out
    assert "PATH: t.md  READ" in out, out


NL = "a\nb"  # a conflicted file whose name holds a newline: one path per line cannot carry it


@pytest.fixture
def newline_repo(tmp_path):
    r = Repo(tmp_path / "nl")
    r.write(NL, "base\n")
    r.commit("base")
    r.git("checkout", "-qb", "pr")
    r.write(NL, "pr\n")
    r.signoff = r.commit("pr side")
    r.git("checkout", "-q", "main")
    r.write(NL, "main\n")
    r.commit("main side")
    r.git("checkout", "-q", "pr")
    return r


def test_a_newline_in_a_conflicted_path_is_instrument_in_verify(newline_repo):
    merged = newline_repo.merge_by_hand("main", {NL: "pr\n"})
    proc, out = run(newline_repo, newline_repo.signoff, merged, "--base", "main")
    assert proc.returncode == 2, out
    assert _result(out).startswith("RESULT: INSTRUMENT") and "holds a newline" in out, out


def test_a_newline_in_a_conflicted_path_is_instrument_in_scope(newline_repo):
    proc, out = run(newline_repo, "--scope", newline_repo.signoff, "--base", "main")
    assert proc.returncode == 2, out
    assert _result(out).startswith("RESULT: INSTRUMENT") and "holds a newline" in out, out


def test_merge_tree_noise_on_stderr_is_not_the_tree_id(repo, tmp_path):
    # The replay reads the tree id from -z stdout only: a warning git prints first must not become it.
    real = shutil.which("git")
    spy = tmp_path / "spybin"
    spy.mkdir()
    (spy / "git").write_text(f'#!/usr/bin/env bash\n[ "$1" = merge-tree ] && echo "warning: noise" >&2\nexec "{real}" "$@"\n')
    (spy / "git").chmod(0o755)
    merged = repo.merge_by_hand("main", {TABLE: UNION, "x.py": X_BOTH, "y.py": "y = 2\n"})
    proc, out = run(repo, repo.signoff, merged, "--base", "main",
                    env_extra={"PATH": f"{spy}{os.pathsep}{os.environ['PATH']}"})
    assert proc.returncode == 0, out
    assert _result(out).startswith("RESULT: CLEAN"), out
