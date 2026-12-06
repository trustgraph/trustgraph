"""Every fleet script reads the file `AOS_PR_SKILLS_ENV` names, in place of the repo's `.aos-pr-skills.env`."""
from __future__ import annotations

import os
import subprocess
import sys
from pathlib import Path

import pytest

SKILL = Path(__file__).resolve().parents[1]
SCRIPTS = SKILL / "scripts"
# The arguments that get each shell reader past its usage check to the source line.
SHELL_READERS = {
    "aos-status.sh": ["7"],
    "create-worktree.sh": ["slug"],
    "lib/failed-steps.sh": ["acme/w", "a" * 40],
    "pr-merge-land.sh": ["7"],
    "pr-sweep.sh": [],
    "pr-thread-watch.sh": ["7"],
    "primary-dirty.sh": [],
    "prepare-worktree.sh": [],
    "worktree-size.sh": [],
}
PY_READERS = {"board_core.py", "aos-project.py", "t3-thread.py", "aos-reports.py", "aos_seats.py", "aos-prune.py",
              "aos-skills-update.py"}


def test_the_reader_list_is_every_script_that_reads_the_config():
    helpers = {"aos_env.py", "lib/aos-env.sh"}
    marks = (".aos-pr-skills.env", "aos_env_file", "aos_env.config", "aos_env.env_file")
    readers = {p.relative_to(SCRIPTS).as_posix() for p in SCRIPTS.rglob("*")
               if p.suffix in {".sh", ".py"} and any(m in p.read_text(encoding="utf-8", errors="replace") for m in marks)}
    readers -= helpers
    assert readers == set(SHELL_READERS) | PY_READERS


@pytest.mark.parametrize("script", sorted(SHELL_READERS))
def test_a_shell_reader_sources_the_named_file(script, tmp_path, monkeypatch):
    config = tmp_path / "named.env"
    config.write_text("exit 42\n")
    monkeypatch.setenv("AOS_PR_SKILLS_ENV", str(config))
    proc = subprocess.run([str(SCRIPTS / script), *SHELL_READERS[script]],
                          capture_output=True, text=True, cwd=tmp_path, timeout=30)
    assert proc.returncode == 42, (proc.returncode, proc.stdout, proc.stderr)


def test_board_core_reads_the_named_file(tmp_path, monkeypatch):
    config = tmp_path / "named.env"
    config.write_text('AOS_PRIORITIES="urgent"\nAOS_KINDS="defect"\nAOS_PARKED="someday"\n'
                      'AOS_UNSCHEDULED=""\nAOS_NOT_AREA=""\n')
    monkeypatch.setenv("AOS_PR_SKILLS_ENV", str(config))
    proc = subprocess.run([sys.executable, "-B", "-c", "import board_core as b; print(b.PRIORITIES, b.KINDS, "
                           "'someday' in b.NOT_NEW)"], cwd=SCRIPTS, capture_output=True, text=True)
    assert proc.stdout.split() == ["('urgent',)", "('defect',)", "True"], proc.stderr


def test_board_core_needs_no_checkout_when_a_file_is_named(tmp_path, monkeypatch):
    (tmp_path / "board_core.py").write_bytes((SCRIPTS / "board_core.py").read_bytes())
    (tmp_path / "aos_env.py").write_bytes((SCRIPTS / "aos_env.py").read_bytes())
    monkeypatch.setenv("AOS_PR_SKILLS_ENV", str(Path(__file__).with_name("fixture.aos-pr-skills.env")))
    proc = subprocess.run([sys.executable, "-B", "-c", "import board_core"], cwd=tmp_path,
                          capture_output=True, text=True)
    assert proc.returncode == 0, proc.stderr


def test_the_fleet_tests_read_the_fixture_not_the_repo():
    assert os.environ["AOS_PR_SKILLS_ENV"] == str(Path(__file__).with_name("fixture.aos-pr-skills.env"))
