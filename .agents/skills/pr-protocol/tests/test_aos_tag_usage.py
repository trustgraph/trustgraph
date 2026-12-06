"""`aos-tag.sh`: the number argument's usage, and a short `--head` expanded."""

import os
import stat
import subprocess
from pathlib import Path

SKILL = Path(__file__).resolve().parents[1]
SCRIPT = SKILL / "scripts" / "aos-tag.sh"

AGENT = "rev-1[pr-review-owner|opus:high]@box1"

_FAKE_GH = """#!/usr/bin/env bash
set -euo pipefail
if [ "$1" = "repo" ]; then echo "example/example"; exit 0; fi
if [ "$1" = "api" ]; then
  for a in "$@"; do
    if [ "$a" = "-F" ]; then cat > "$FAKE_GH_STORE"; echo "1"; exit 0; fi
  done
  cat "$FAKE_GH_STORE"; exit 0
fi
exit 1
"""


def _git(cwd, *args):
    return subprocess.run(["git", *args], cwd=cwd, check=True, capture_output=True, text=True).stdout.strip()


def _repo(tmp_path):
    co = tmp_path / "co"
    co.mkdir()
    _git(co, "init", "-q", "-b", "main")
    _git(co, "config", "user.email", "t@example.invalid")
    _git(co, "config", "user.name", "t")
    (co / "f").write_text("x\n")
    _git(co, "add", "f")
    _git(co, "commit", "-qm", "base")
    return co


def _run(tmp_path, *args):
    bin_dir = tmp_path / "bin"
    bin_dir.mkdir(exist_ok=True)
    gh = bin_dir / "gh"
    gh.write_text(_FAKE_GH)
    gh.chmod(gh.stat().st_mode | stat.S_IEXEC)
    body = tmp_path / "body.txt"
    body.write_text("signed off\n")
    env = os.environ.copy()
    env.update(PATH=f"{bin_dir}:{env['PATH']}", FAKE_GH_STORE=str(tmp_path / "posted"),
               AOS_AGENT=AGENT, AOS_SKILL="pr-review-owner")
    cwd = tmp_path / "co" if (tmp_path / "co").exists() else tmp_path
    return subprocess.run(["bash", str(SCRIPT), *args, "--body-file", str(body)],
                          env=env, capture_output=True, text=True, cwd=cwd)


def test_the_usage_names_a_number_not_pr_or_issue():
    head = SCRIPT.read_text().splitlines()[3]
    assert "usage: aos-tag.sh <number> <action>" in head


def test_a_word_for_the_number_prints_the_usage(tmp_path):
    proc = _run(tmp_path, "pr", "123", "signoff")
    assert proc.returncode == 2
    assert "usage: aos-tag.sh <number> <action>" in proc.stderr
    assert "the PR, issue or board issue number" in proc.stderr
    assert not (tmp_path / "posted").exists()


def test_a_unique_short_head_is_expanded_to_the_full_sha(tmp_path):
    full = _git(_repo(tmp_path), "rev-parse", "HEAD")
    proc = _run(tmp_path, "1", "signoff", "--head", full[:10])
    assert proc.returncode == 0, proc.stderr
    assert f" head={full} -->" in (tmp_path / "posted").read_text().split("\n")[0]
    assert f"--head {full[:10]} is {full}" in proc.stderr


def test_a_short_head_git_cannot_resolve_is_refused(tmp_path):
    _repo(tmp_path)
    proc = _run(tmp_path, "1", "signoff", "--head", "0123456789")
    assert proc.returncode == 2
    assert "--head must be a full 40-char sha" in proc.stderr
    assert not (tmp_path / "posted").exists()


def test_a_ref_name_is_never_taken_for_a_head(tmp_path):
    _repo(tmp_path)
    proc = _run(tmp_path, "1", "signoff", "--head", "main")
    assert proc.returncode == 2
    assert "--head must be a full 40-char sha" in proc.stderr


def test_a_short_head_that_names_a_ref_is_refused(tmp_path):
    co = _repo(tmp_path)
    full = _git(co, "rev-parse", "HEAD")
    _git(co, "branch", "cafe")
    assert not full.startswith("cafe")
    proc = _run(tmp_path, "1", "signoff", "--head", "cafe")
    assert proc.returncode == 2
    assert "--head must be a full 40-char sha" in proc.stderr
    assert not (tmp_path / "posted").exists()
