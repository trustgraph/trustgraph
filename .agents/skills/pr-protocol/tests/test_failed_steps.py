"""`lib/failed-steps.sh`: the failed steps of the newest run a REQUIRED job failed in."""
from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

import pytest

SKILL = Path(__file__).resolve().parents[1]
SCRIPT = SKILL / "scripts" / "lib" / "failed-steps.sh"
SHA = "a" * 40

# Serves `actions/runs?head_sha=` and `actions/runs/<id>/jobs` by running the
# caller's own `--jq` over REST-shaped payloads, so the filter under test is
# the script's, not a restatement of it.
FAKE_GH = f"#!{sys.executable}\n" + r'''import json, os, re, subprocess, sys
if os.environ.get("FAKE_GH_HINT"):
    sys.stderr.write("hint: if you need to wait, use this instead of polling:\n")
args = sys.argv[1:]
runs = json.loads(os.environ["FAKE_RUNS"])
jq = args[args.index("--jq") + 1]
if "/jobs" in args[1]:
    rid = int(re.search(r"/runs/(\d+)/jobs", args[1]).group(1))
    payload = {"jobs": next(r["jobs"] for r in runs if r["id"] == rid)}
else:
    payload = {"workflow_runs": [{k: v for k, v in r.items() if k != "jobs"} for r in runs]}
sys.exit(subprocess.run(["jq", "-r", jq], input=json.dumps(payload), text=True).returncode)
'''


def _job(name, conclusion="success", steps=()):
    return {"name": name, "conclusion": conclusion,
            "steps": [{"name": s, "conclusion": "failure"} for s in steps]}


def _run(rid, started, jobs):
    failed = any(j["conclusion"] == "failure" for j in jobs)
    return {"id": rid, "run_started_at": started,
            "conclusion": "failure" if failed else "success", "jobs": jobs}


@pytest.fixture
def steps(tmp_path):
    if shutil.which("jq") is None:
        pytest.skip("jq is a hard dependency of the script under test")
    (tmp_path / "gh").write_text(FAKE_GH)
    (tmp_path / "gh").chmod(0o755)

    def run(runs, hint=False):
        env = {k: v for k, v in os.environ.items() if k != "AOS_CI_CHECKS"}
        env.update(PATH=f"{tmp_path}{os.pathsep}{os.environ['PATH']}",
                   FAKE_RUNS=json.dumps(runs), FAKE_GH_HINT="1" if hint else "")
        return subprocess.run([str(SCRIPT), "acme/widgets", SHA],
                              capture_output=True, text=True, env=env)
    return run


def test_a_required_jobs_failed_step_is_named(steps):
    proc = steps([_run(1, "2026-01-01T09:00:00Z",
                       [_job("suites", "failure", ["Set up the test environment"])])])
    assert proc.returncode == 0, proc.stderr
    assert proc.stdout.splitlines() == ["RUN: 1", "STEP: Set up the test environment"]


def test_a_failed_mac_job_in_the_same_run_is_not_named(steps):
    proc = steps([_run(1, "2026-01-01T09:00:00Z",
                       [_job("suites", "failure", ["Set up the test environment"]),
                        _job("macos", "failure", ["Run the whole suite"])])])
    assert proc.returncode == 0, proc.stderr
    assert proc.stdout.splitlines() == ["RUN: 1", "STEP: Set up the test environment"]


def test_a_newer_run_only_the_mac_job_failed_in_is_passed_over(steps):
    proc = steps([
        _run(1, "2026-01-01T09:00:00Z",
             [_job("sandbox", "failure", ["Set up the sandbox runtime"])]),
        _run(2, "2026-01-01T09:30:00Z",
             [_job("suites", "skipped"), _job("macos", "failure", ["Run the whole suite"])]),
    ])
    assert proc.returncode == 0, proc.stderr
    assert proc.stdout.splitlines() == ["RUN: 1", "STEP: Set up the sandbox runtime"]


def test_only_the_mac_job_failed_is_no_red_to_read(steps):
    proc = steps([_run(2, "2026-01-01T09:30:00Z",
                       [_job("macos", "failure", ["Run the whole suite"])])])
    assert proc.returncode == 1, proc.stdout + proc.stderr
    assert proc.stdout == ""


def test_of_two_runs_a_required_job_failed_in_the_newer_decides(steps):
    proc = steps([
        _run(2, "2026-01-01T09:30:00Z",
             [_job("sandbox", "failure", ["Set up the sandbox runtime"])]),
        _run(1, "2026-01-01T09:00:00Z",
             [_job("suites", "failure", ["Run the suites"])]),
    ])
    assert proc.returncode == 0, proc.stderr
    assert proc.stdout.splitlines() == ["RUN: 2", "STEP: Set up the sandbox runtime"]


def test_a_gh_hint_on_stderr_is_not_read_as_a_run_id(steps):
    proc = steps([_run(1, "2026-01-01T09:00:00Z",
                       [_job("suites", "failure", ["Set up the test environment"])])], hint=True)
    assert proc.returncode == 0, proc.stderr
    assert proc.stdout.splitlines() == ["RUN: 1", "STEP: Set up the test environment"]
