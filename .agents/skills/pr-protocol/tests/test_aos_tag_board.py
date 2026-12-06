"""`aos-tag.sh` board actions: the lane field and who may carry it."""
import os
import stat
import subprocess
from pathlib import Path

import pytest

SKILL = Path(__file__).resolve().parents[1]
SCRIPT = SKILL / "scripts" / "aos-tag.sh"

AGENT = "lane-a1[pr-coordinator|opus:high]@box1"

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
    body.write_text("t3: thread=abc\n")
    env = os.environ.copy()
    env.update(PATH=f"{bin_dir}:{env['PATH']}", FAKE_GH_STORE=str(tmp_path / "posted"),
               AOS_AGENT=AGENT, AOS_SKILL="pr-coordinator")
    return subprocess.run(["bash", str(SCRIPT), "7", *args, "--body-file", str(body)],
                          env=env, capture_output=True, text=True, cwd=tmp_path)


@pytest.mark.parametrize("action", ["register", "directive", "lane-report"])
def test_lane_actions_carry_the_lane_in_the_tag(tmp_path, action):
    proc = _run(tmp_path, action, "--lane", "a")
    assert proc.returncode == 0, proc.stderr
    first = (tmp_path / "posted").read_text().split("\n")[0]
    assert first == f"<!-- @aos action={action} skill=pr-coordinator agent={AGENT} lane=a -->"


@pytest.mark.parametrize("action", ["register", "directive", "lane-report"])
def test_lane_actions_refuse_without_a_lane(tmp_path, action):
    proc = _run(tmp_path, action)
    assert proc.returncode == 2
    assert f"action={action} needs --lane" in proc.stderr
    assert not (tmp_path / "posted").exists()


def test_all_is_a_directive_lane_only(tmp_path):
    assert _run(tmp_path, "directive", "--lane", "all").returncode == 0
    proc = _run(tmp_path, "register", "--lane", "all")
    assert proc.returncode == 2
    assert "--lane all is directive's only" in proc.stderr


def test_lane_on_a_pr_action_is_refused(tmp_path):
    proc = _run(tmp_path, "hold", "--lane", "a")
    assert proc.returncode == 2
    assert "--lane is a board action's only" in proc.stderr


def test_lane_name_shape(tmp_path):
    proc = _run(tmp_path, "register", "--lane", "A b")
    assert proc.returncode == 2
    assert "--lane must be lowercase" in proc.stderr


@pytest.mark.parametrize("action", ["director-claim", "design-done", "stand-down"])
def test_board_actions_without_a_required_lane(tmp_path, action):
    proc = _run(tmp_path, action)
    assert proc.returncode == 0, proc.stderr


def test_stand_down_may_name_its_lane(tmp_path):
    proc = _run(tmp_path, "stand-down", "--lane", "b")
    assert proc.returncode == 0, proc.stderr
    assert " lane=b -->" in (tmp_path / "posted").read_text().split("\n")[0]
