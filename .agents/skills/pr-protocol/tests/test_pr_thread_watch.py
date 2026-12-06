"""`pr-thread-watch.sh`'s SUITES field: the sha's check runs, never the PR rollup."""
from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

import pytest

SKILL = Path(__file__).resolve().parents[1]
SCRIPT = SKILL / "scripts" / "pr-thread-watch.sh"

FAKE_GH = f"#!{sys.executable}\n" + r'''import json, os, subprocess, sys

args = sys.argv[1:]

def jq(filter_str, data):
    p = subprocess.run(["jq", "-r", filter_str], input=json.dumps(data),
                       capture_output=True, text=True)
    return p.stdout

if args[:2] == ["repo", "view"]:
    sys.stdout.write(os.environ.get("FAKE_REPO", "acme/widgets")); sys.exit(0)

jq_idx = args.index("--jq") if "--jq" in args else None
filt = args[jq_idx + 1] if jq_idx is not None else None

def next_head():
    # A file of heads, one per `pr view` read, the last one repeating: the
    # head moves between polls without the fake keeping any other state.
    seq = os.environ.get("FAKE_HEAD_SEQ")
    if not seq:
        return os.environ.get("FAKE_HEAD", "")
    with open(seq) as f:
        heads = f.read().split()
    if len(heads) > 1:
        with open(seq, "w") as f:
            f.write("\n".join(heads[1:]))
    return heads[0]

if args[:2] == ["pr", "view"]:
    data = {
        "state": os.environ.get("FAKE_STATE", "OPEN"),
        "headRefOid": next_head(),
        "labels": [{"name": n} for n in json.loads(os.environ.get("FAKE_LABELS", "[]"))],
    }
    sys.stdout.write(jq(filt, data) if filt else json.dumps(data))
    sys.exit(0)

if args[:1] == ["api"] and len(args) > 1:
    url = args[1]
    # `check-run-verdicts.sh`'s own read: one REST-shaped run per line,
    # whatever event started it (#1428) — matches the aos-status fake.
    if "/check-runs" in url:
        for r in json.loads(os.environ.get("FAKE_CHECK_RUNS", "[]")):
            sys.stdout.write(json.dumps(r) + "\n")
        sys.exit(0)
    items = json.loads(os.environ.get(
        "FAKE_COMMENTS" if url.endswith("/comments") or "/issues/" in url
        else "FAKE_REVIEWS", "[]"))
    sys.stdout.write(jq(filt, items) if filt else "".join(json.dumps(i) + "\n" for i in items))
    sys.exit(0)

sys.exit(1)
'''


def _run(name, conclusion, started, event="pull_request"):
    return {"name": name, "conclusion": conclusion, "status": "completed",
            "started_at": started, "event": event,
            "details_url": "https://github.com/acme/widgets/actions/runs/1/job/1"}


@pytest.fixture
def watch(tmp_path):
    if shutil.which("jq") is None:
        pytest.skip("jq is a hard dependency of the script under test")
    bindir = tmp_path / "bin"
    bindir.mkdir()
    (bindir / "gh").write_text(FAKE_GH)
    (bindir / "gh").chmod(0o755)

    def run(*, head="a" * 40, state="OPEN", labels=(), runs=None,
            comments=None, reviews=None, args=("7",), heads=None, timeout=None):
        env = dict(os.environ,
                   PATH=f"{bindir}{os.pathsep}{os.environ['PATH']}",
                   FAKE_STATE=state, FAKE_HEAD=head,
                   FAKE_LABELS=json.dumps(list(labels)),
                   FAKE_CHECK_RUNS=json.dumps(runs if runs is not None else []),
                   FAKE_COMMENTS=json.dumps(comments or []),
                   FAKE_REVIEWS=json.dumps(reviews or []))
        if heads is not None:
            seq = tmp_path / "heads"
            seq.write_text("\n".join(heads))
            env["FAKE_HEAD_SEQ"] = str(seq)
        proc = subprocess.run([str(SCRIPT), *args], capture_output=True,
                              text=True, env=env, timeout=timeout)
        return proc, proc.stdout + proc.stderr
    return run


def _baseline(out):
    lines = [l for l in out.splitlines() if l.startswith("PR7 ")]
    assert len(lines) == 1, out
    return lines[0]


def test_a_workflow_dispatch_rerun_the_rollup_never_carries_shows_in_suites(watch):
    runs = [
        _run("suites", "failure", "2026-01-01T09:00:00Z", event="pull_request"),
        _run("suites", "success", "2026-01-01T09:10:00Z", event="workflow_dispatch"),
        _run("sandbox", "success", "2026-01-01T09:00:00Z"),
    ]
    proc, out = watch(runs=runs)
    assert proc.returncode == 0, out
    line = _baseline(out)
    assert "suites=SUCCESS" in line, out
    assert "sandbox=SUCCESS" in line, out


def test_no_runs_at_all_reads_absent(watch):
    proc, out = watch(runs=[])
    line = _baseline(out)
    assert "suites=ABSENT" in line, out
    assert "sandbox=ABSENT" in line, out


def test_baseline_reports_state_and_head(watch):
    proc, out = watch(head="deadbeef" * 5, labels=["ci-signoff"])
    line = _baseline(out)
    assert "OPEN" in line, out
    assert "deadbeef" in line, out
    assert "labels=ci-signoff" in line, out


def test_until_change_exits_on_the_first_post_baseline_line(watch):
    a, b = "a" * 40, "b" * 40
    proc, out = watch(args=("--poll", "1", "--until-change", "7"),
                      heads=[a, a, b], timeout=30)
    assert proc.returncode == 0, out
    lines = out.splitlines()
    assert lines[0].startswith(f"PR7 OPEN head={a}"), out
    assert lines[1:] == [f"HEAD PR7 {a} -> {b}"], out


def test_until_change_keeps_polling_while_nothing_moves(watch):
    with pytest.raises(subprocess.TimeoutExpired) as exc:
        watch(args=("--poll", "1", "--until-change", "7"), timeout=3)
    out = exc.value.stdout or b""
    out = out.decode() if isinstance(out, bytes) else out
    assert out.count("PR7 OPEN") == 1, out


def test_until_change_needs_poll(watch):
    proc, out = watch(args=("--until-change", "7"))
    assert proc.returncode == 2, out
    assert "--until-change needs --poll" in out, out


def test_a_rearm_with_its_state_file_hears_what_landed_between_runs(watch, tmp_path):
    a, b = "a" * 40, "b" * 40
    state = tmp_path / "watch.state"
    args = ("--poll", "1", "--until-change", "--state", str(state), "7")
    seen = {"id": 4, "body": "seen before the exit"}
    proc, out = watch(args=args, heads=[a, b], labels=["wip"], comments=[seen], timeout=30)
    assert proc.returncode == 0, out
    assert f"HEAD PR7 {a} -> {b}" in out, out
    # Posted after that exit and before the re-arm: no baseline may absorb it.
    proc, out = watch(args=args, head=b, labels=["wip"], timeout=30,
                      comments=[seen, {"id": 5, "body": "landed between runs"}])
    assert proc.returncode == 0, out
    assert out.splitlines() == [f"PR7 OPEN head={b} resumed from {state}",
                                "COMMENT PR7 id=5 action=untagged agent=-"], out


def test_a_state_file_from_another_pr_is_refused(watch, tmp_path):
    state = tmp_path / "watch.state"
    state.write_text("pr 8\n")
    proc, out = watch(args=("--state", str(state), "7"))
    assert proc.returncode == 2, out
    assert "is PR8's, not PR7's" in out, out


@pytest.mark.parametrize("text", ["", "not a cursor\n", "pr 7\n"])
def test_an_empty_or_corrupt_state_file_is_refused_as_unreadable(watch, tmp_path, text):
    state = tmp_path / "watch.state"
    state.write_text(text)
    proc, out = watch(args=("--state", str(state), "7"))
    assert proc.returncode == 2, out
    assert f"--state {state} is unreadable" in out, out


def test_a_poll_ends_on_its_own_with_a_rearm_line_at_its_time_limit(watch, tmp_path):
    state = tmp_path / "watch.state"
    proc, out = watch(args=("--poll", "1", "--lifetime-m", "0", "--state", str(state), "7"), timeout=30)
    assert proc.returncode == 0, out
    lines = out.splitlines()
    assert lines[0].startswith("PR7 OPEN head="), out
    assert lines[1:] == [f"WATCH-END|rearm|state={state}"], out


def test_a_poll_with_no_state_file_ends_with_state_none(watch):
    proc, out = watch(args=("--poll", "1", "--until-change", "--lifetime-m", "0", "7"), timeout=30)
    assert proc.returncode == 0, out
    assert out.splitlines()[-1] == "WATCH-END|rearm|state=none", out


@pytest.mark.parametrize("value", ["x", "", "12345"])
def test_lifetime_m_needs_whole_minutes_of_at_most_four_digits(watch, value):
    proc, out = watch(args=("--poll", "1", "--lifetime-m", value, "7"), timeout=30)
    assert proc.returncode == 2, out
    assert "--lifetime-m takes whole minutes, at most 4 digits" in out, out


def test_a_leading_zero_lifetime_reads_as_decimal_minutes(watch):
    with pytest.raises(subprocess.TimeoutExpired) as exc:
        watch(args=("--poll", "1", "--lifetime-m", "08", "7"), timeout=3)
    out = exc.value.stdout or b""
    out = out.decode() if isinstance(out, bytes) else out
    assert "WATCH-" not in out, out
