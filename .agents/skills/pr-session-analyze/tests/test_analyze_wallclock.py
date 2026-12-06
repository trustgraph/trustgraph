"""analyze_wallclock counts a test run only where a command runs a suite."""

from __future__ import annotations

import importlib.util
import json
import sys
from pathlib import Path

import pytest

SCRIPTS = Path(__file__).resolve().parents[1] / "scripts"
sys.path.insert(0, str(SCRIPTS))
_spec = importlib.util.spec_from_file_location("analyze_wallclock", SCRIPTS / "analyze_wallclock.py")
wall = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(wall)

# (command, runs a suite, runs pytest serial)
CASES = [
    ("cat log | grep -c pytest", False, False),
    ("grep -n pytest file", False, False),
    ('until ! ps -p 3151586 >/dev/null; do sleep 5; done; echo "pytest finished"', False, False),
    ("uv run pytest tests/ --numprocesses 4", True, False),
    ("pytest -n4 x", True, False),
    ("timeout 600 uv run --project /p python -m pytest -q -x -n 6 t", True, False),
    ("cd /x && TEST_WORKERS=4 uv run --project a/b python -m pytest t -n 6 --dist worksteal", True, False),
    ("TEST_WORKERS=4 just test-changed > log 2>&1", True, False),
    ("TEST_WORKERS=4 uv run pytest tests/ -q", True, True),
    ("uv run --project pkg pytest tests/gates/ -q 2>&1 | tail -20", True, True),
    ("python3 -m pytest t", True, True),
    ("pkg/.venv/bin/python -m pytest t -q", True, True),
    ("env PATH=/x/bin:$PATH pkg/.venv/bin/python -m pytest t -n 2", True, False),
    (".venv/bin/pytest t", True, True),
]


@pytest.mark.parametrize(("cmd", "runs", "serial"), CASES)
def test_a_run_is_a_command_that_runs_a_suite(cmd, runs, serial):
    assert (bool(wall.test_runs(cmd)), wall.is_serial(cmd)) == (runs, serial)


def _line(ts, kind, content):
    return json.dumps({"type": kind, "timestamp": ts, "message": {"content": content}})


def test_an_owner_wait_through_ask_user_question_is_idle_not_tools(tmp_path):
    transcript = tmp_path / "s.jsonl"
    transcript.write_text(
        "\n".join(
            [
                _line("2026-09-26T10:00:00Z", "user", "go"),
                _line("2026-09-26T10:00:05Z", "assistant", [{"type": "tool_use", "id": "q", "name": "AskUserQuestion", "input": {"questions": [{"question": "Ship it?"}]}}]),
                _line("2026-09-26T11:00:05Z", "user", [{"type": "tool_result", "tool_use_id": "q", "content": "yes"}]),
            ]
        )
    )
    r = wall.analyze(transcript, None)
    assert sum(r["tools"].values()) == 0
    assert r["idle"] == 3600
    assert "Ship it?" in r["gaps"][0][2]


def test_the_serial_pytest_figure_shows_only_where_pytest_ran():
    just = [("a", None, 120.0, "just test", False)]
    assert wall.runs_line(just) == "test runs: 1, 2 min"
    serial = just + [("a", None, 60.0, "pytest tests/x.py", False)]
    assert wall.runs_line(serial) == "test runs: 2, 3 min; serial hand-typed pytest: 1, 1 min"
