"""`aos-tag.sh --for`: a recovery act names the one seat it nulls."""
import os
import stat
import subprocess
from pathlib import Path

SKILL = Path(__file__).resolve().parents[1]
SCRIPT = SKILL / "scripts" / "aos-tag.sh"

AGENT = "coord-1[pr-coordinator|opus:high]@box1"
DEAD = "impl-2[pr-implementer|sonnet:high]@box1"
HEAD = "a" * 40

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


def _run(tmp_path, *args):
    bin_dir = tmp_path / "bin"
    bin_dir.mkdir(exist_ok=True)
    gh = bin_dir / "gh"
    gh.write_text(_FAKE_GH)
    gh.chmod(gh.stat().st_mode | stat.S_IEXEC)
    body = tmp_path / "body.txt"
    body.write_text("clearing a stopped seat\n")
    env = os.environ.copy()
    env.update(PATH=f"{bin_dir}:{env['PATH']}", FAKE_GH_STORE=str(tmp_path / "posted"),
               AOS_AGENT=AGENT, AOS_SKILL="pr-coordinator")
    return subprocess.run(["bash", str(SCRIPT), "1", *args, "--body-file", str(body)],
                          env=env, capture_output=True, text=True, cwd=tmp_path)


def test_hold_clear_for_names_the_seat_in_the_tag(tmp_path):
    proc = _run(tmp_path, "hold-clear", "--head", HEAD, "--for", DEAD)
    assert proc.returncode == 0, proc.stderr
    first = (tmp_path / "posted").read_text().split("\n")[0]
    assert first == (f"<!-- @aos action=hold-clear skill=pr-coordinator agent={AGENT} "
                     f"head={HEAD} for={DEAD} -->")


def test_review_release_takes_for_too(tmp_path):
    proc = _run(tmp_path, "review-release", "--for", DEAD)
    assert proc.returncode == 0, proc.stderr
    assert f" for={DEAD} -->" in (tmp_path / "posted").read_text()


def test_for_on_an_action_that_nulls_nothing_is_refused(tmp_path):
    proc = _run(tmp_path, "hold", "--for", DEAD)
    assert proc.returncode == 2
    assert "--for is review-release, hold-clear and issue-claim's only" in proc.stderr
    assert not (tmp_path / "posted").exists()


def test_issue_claim_names_its_pr_and_the_seat_it_takes_over_from(tmp_path):
    proc = _run(tmp_path, "issue-claim", "--pr", "42", "--for", DEAD)
    assert proc.returncode == 0, proc.stderr
    first = (tmp_path / "posted").read_text().split("\n")[0]
    assert first == f"<!-- @aos action=issue-claim skill=pr-coordinator agent={AGENT} pr=42 for={DEAD} -->"


def test_issue_claim_without_its_pr_is_refused(tmp_path):
    proc = _run(tmp_path, "issue-claim")
    assert proc.returncode == 2
    assert "needs --pr" in proc.stderr


def test_pr_on_another_action_is_refused(tmp_path):
    proc = _run(tmp_path, "hold", "--pr", "42")
    assert proc.returncode == 2
    assert "--pr is issue-claim's only" in proc.stderr
    assert not (tmp_path / "posted").exists()


def test_for_must_be_a_full_signature(tmp_path):
    proc = _run(tmp_path, "hold-clear", "--head", HEAD, "--for", "impl-2")
    assert proc.returncode == 2
    assert "--for must be a full signature" in proc.stderr
    assert not (tmp_path / "posted").exists()
