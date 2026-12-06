"""t3-thread.py: the settle guard before a merge, and the done and start title marks."""
from __future__ import annotations

import json
import os
import subprocess
import sys
from pathlib import Path

import pytest

SCRIPT = Path(__file__).resolve().parents[1] / "scripts" / "t3-thread.py"
FIXTURE_CONFIG = Path(__file__).with_name("fixture.aos-pr-skills.env")


@pytest.fixture
def t3(tmp_path: Path):
    """A stub `t3` that serves `thread show` from <tmp>/threads/<id>.json, a T3 home, and a git checkout to run in."""
    threads = tmp_path / "threads"
    threads.mkdir()
    bin_dir = tmp_path / "bin"
    bin_dir.mkdir()
    stub = bin_dir / "t3"
    stub.write_text(
        f'#!/bin/sh\nf="{threads}/$3.json"\n[ -f "$f" ] || {{ echo "no thread $3" >&2; exit 1; }}\n'
        'printf \'{"thread": %s}\' "$(cat "$f")"\n'
    )
    stub.chmod(0o755)
    board = bin_dir / "board"
    board.write_text("#!/bin/sh\necho BOARD|none\n")
    board.chmod(0o755)
    home = tmp_path / "t3home"
    (home / "userdata").mkdir(parents=True)
    repo = tmp_path / "repo"
    repo.mkdir()
    subprocess.run(["git", "init", "-q", str(repo)], check=True)

    class T3:
        def thread(self, tid: str, title: str = "Fix the thing", pinned: bool = False,
                   parent: str | None = None, project: str = "proj-1", relation: str = "subagent", orphan: bool = False) -> None:
            (threads / f"{tid}.json").write_text(json.dumps({
                "threadId": tid, "projectId": project, "title": title, "pinned": pinned,
                "parentThreadId": parent, "relationshipToParent": relation if parent or orphan else None,
            }))

        def settings(self, on_merge: bool | None, override: bool | None = None) -> None:
            s: dict = {} if on_merge is None else {"sidebarAutoSettleOnMerge": on_merge}
            if override is not None:
                s["projectSettingsOverrides"] = {"proj-1": {"sidebarAutoSettleOnMerge": override}}
            (home / "userdata" / "settings.json").write_text(json.dumps(s))

        def run(self, *args: str, thread: str | None = "t-main", **config: str) -> subprocess.CompletedProcess:
            cfg = tmp_path / "aos-pr-skills.env"
            cfg.write_text(FIXTURE_CONFIG.read_text() + "".join(f'{k}="{v}"\n' for k, v in config.items()))
            env = {**os.environ, "PATH": f"{bin_dir}:{os.environ['PATH']}", "T3CODE_HOME": str(home),
                   "AOS_PR_SKILLS_ENV": str(cfg), "AOS_BOARD_PY": str(board)}
            env.pop("T3CODE_THREAD_ID", None)
            if thread:
                env["T3CODE_THREAD_ID"] = thread
            return subprocess.run([sys.executable, str(SCRIPT), *args], cwd=repo, env=env,
                                  capture_output=True, text=True, timeout=60)

        def board(self, line: str) -> None:
            board.write_text(f"#!/bin/sh\necho '{line}'\n")

        def record(self, tid: str) -> Path:
            return repo / ".aos" / "fleet" / f"t3-pinned-{tid}"

    return T3()


def test_outside_t3_every_command_is_silent(t3):
    for args in (["guard"], ["done", "ok"], ["start"], ["unpinned", "t-main"]):
        r = t3.run(*args, thread=None)
        assert (r.returncode, r.stdout) == (0, ""), args


def test_guard_is_clear_when_the_project_does_not_settle_on_merge(t3):
    t3.thread("t-main")
    t3.settings(on_merge=True, override=False)
    r = t3.run("guard", AOS_SETTLE_GUARD="pin")
    assert r.returncode == 0, r.stderr
    assert r.stdout.startswith("GUARD|clear|")
    assert "T3|" not in r.stdout


def test_with_no_saved_setting_t3_settles_on_merge(t3):
    t3.thread("t-main")
    assert t3.run("guard").returncode == 1
    t3.settings(on_merge=None)
    assert t3.run("guard").returncode == 1


def test_guard_pins_a_fork_itself_not_its_parent(t3):
    t3.thread("t-main")
    t3.thread("t-fork", parent="t-main", relation="fork")
    t3.settings(on_merge=True)
    assert "T3|pin|t-fork" in t3.run("guard", thread="t-fork", AOS_SETTLE_GUARD="pin").stdout.splitlines()


def test_a_guard_that_crashes_exits_2_never_1(t3, tmp_path):
    (tmp_path / "threads" / "t-main.json").write_text('{"threadId": "t-main"}')
    r = t3.run("guard", AOS_SETTLE_GUARD="pin")
    assert r.returncode == 2
    assert "GUARD|" not in r.stdout


def test_guard_pins_the_top_level_thread_and_records_it(t3):
    t3.thread("t-main")
    t3.thread("t-child", parent="t-main")
    t3.settings(on_merge=True)
    r = t3.run("guard", thread="t-child", AOS_SETTLE_GUARD="pin")
    assert r.returncode == 1
    assert "T3|pin|t-main" in r.stdout.splitlines()
    assert "GUARD|stop|" in r.stdout
    assert t3.record("t-main").is_file()


def test_guard_is_clear_on_a_pinned_thread(t3):
    t3.thread("t-main", pinned=True)
    t3.settings(on_merge=True)
    r = t3.run("guard", AOS_SETTLE_GUARD="pin")
    assert r.returncode == 0
    assert not t3.record("t-main").exists()


def test_guard_none_stops_with_advice(t3):
    t3.thread("t-main")
    t3.settings(on_merge=True)
    r = t3.run("guard")
    assert r.returncode == 1
    assert "Turn off auto-settle on merge for project proj-1" in r.stdout
    assert "T3|" not in r.stdout


def test_guard_that_cannot_read_t3_exits_2(t3):
    t3.settings(on_merge=True)
    r = t3.run("guard", thread="t-gone", AOS_SETTLE_GUARD="pin")
    assert r.returncode == 2
    assert "cannot read T3" in r.stderr


def test_done_marks_unpins_its_own_pin_and_settles_last(t3):
    t3.thread("t-main")
    t3.settings(on_merge=True)
    assert t3.run("guard", AOS_SETTLE_GUARD="pin").returncode == 1
    t3.thread("t-main", pinned=True)
    r = t3.run("done", "landed #12\nand #13", AOS_DONE_PREFIX="[DONE] ", AOS_DONE_SETTLE="yes")
    assert r.returncode == 0, r.stderr
    assert r.stdout.splitlines() == [
        "DONE|landed #12 and #13",
        "T3|rename|t-main|[DONE] Fix the thing",
        "T3|unpin|t-main",
        "AFTER|unpin|t-main|if the unpin succeeded, run t3-thread.py unpinned t-main",
        "T3|settle|t-main",
    ]
    assert t3.record("t-main").exists()


def test_unpinned_deletes_the_pin_record_and_a_later_done_prints_no_unpin(t3):
    t3.thread("t-main")
    t3.settings(on_merge=True)
    assert t3.run("guard", AOS_SETTLE_GUARD="pin").returncode == 1
    t3.thread("t-main", pinned=True)
    r = t3.run("unpinned", "t-main")
    assert (r.returncode, r.stdout, r.stderr) == (0, "", "")
    assert not t3.record("t-main").exists()
    assert t3.run("unpinned", "t-main").returncode == 0
    assert "unpin" not in t3.run("done", "ok").stdout


def test_unpinned_refuses_a_thread_id_that_is_not_a_name(t3):
    t3.thread("t-main")
    t3.record("a").mkdir(parents=True)
    victim = t3.record("x")
    victim.write_text("")
    r = t3.run("unpinned", "a/../t3-pinned-x")
    assert r.returncode == 2 and "unpinned" in r.stderr
    assert victim.exists()


@pytest.mark.parametrize(
    "tid",
    ["mcp:launch:070557de6adcd4b7a7c300962125a4b80cb7c038", "thread:delegated-task:command%3Amcp%3Alaunch%3Aab12"],
)
def test_unpinned_takes_a_real_t3_thread_id(t3, tid):
    t3.thread("t-main")
    record = t3.record(tid)
    record.parent.mkdir(parents=True, exist_ok=True)
    record.write_text("")
    r = t3.run("unpinned", tid)
    assert (r.returncode, r.stdout, r.stderr) == (0, "", "")
    assert not record.exists()


def test_done_runs_the_prune_after_done_and_prints_its_summary(t3, tmp_path):
    t3.thread("t-main")
    cmd = tmp_path / "prune"
    cmd.write_text("#!/bin/sh\necho keep x\necho 'prune-worktrees: 2 trees pruned, 5 kept'\necho kept by reason: dirty 5\n")
    cmd.chmod(0o755)
    r = t3.run("done", "merged", AOS_DONE_PRUNE=f"{cmd} --idle 1h", AOS_DONE_SETTLE="yes")
    assert r.returncode == 0, r.stderr
    assert r.stdout.splitlines() == [
        "DONE|merged",
        "PRUNE|prune-worktrees: 2 trees pruned, 5 kept",
        "T3|rename|t-main|✅ Fix the thing",
        "T3|settle|t-main",
    ]


@pytest.mark.parametrize("body", ["echo oops >&2; exit 3", None])
def test_a_prune_failure_prints_one_warn_line_and_done_still_settles(t3, tmp_path, body):
    t3.thread("t-main")
    cmd = tmp_path / "prune"
    if body is not None:
        cmd.write_text(f"#!/bin/sh\n{body}\n")
        cmd.chmod(0o755)
    r = t3.run("done", "merged", AOS_DONE_PRUNE=str(cmd), AOS_DONE_SETTLE="yes")
    assert r.returncode == 0, r.stderr
    lines = r.stdout.splitlines()
    assert lines[0] == "DONE|merged" and lines[-1] == "T3|settle|t-main"
    warn = [ln for ln in lines if ln.startswith("WARN|prune: ")]
    assert len(warn) == 1 and not any(ln.startswith("PRUNE|") for ln in lines)
    if body is not None:
        assert warn[0] == "WARN|prune: exit 3: oops"


def test_done_leaves_a_pin_it_did_not_make_and_does_not_double_the_prefix(t3):
    t3.thread("t-main", title="✅ Fix the thing", pinned=True)
    r = t3.run("done", "ok")
    assert r.returncode == 0, r.stderr
    assert r.stdout.splitlines() == ["DONE|ok"]


def test_start_takes_the_prefix_off(t3):
    t3.thread("t-main", title="✅ Fix the thing")
    assert t3.run("start").stdout.splitlines() == ["T3|rename|t-main|Fix the thing"]
    t3.thread("t-main", title="Fix the thing")
    assert t3.run("start").stdout == ""


def test_done_tells_a_live_director(t3):
    t3.thread("t-main")
    t3.board("BOARD|7|opened=2026-11-18|rotate=no|director=d|thread=t-boss|heartbeat_m=3|live=yes")
    assert "T3|send|t-boss|done: Fix the thing: ok" in t3.run("done", "ok").stdout.splitlines()
    t3.board("BOARD|7|opened=2026-11-18|rotate=no|director=d|thread=t-boss|heartbeat_m=90|live=no")
    assert "T3|send" not in t3.run("done", "ok").stdout


def test_done_keeps_the_pin_record_until_the_thread_shows_unpinned(t3):
    t3.thread("t-main")
    t3.settings(on_merge=True)
    assert t3.run("guard", AOS_SETTLE_GUARD="pin").returncode == 1
    t3.thread("t-main", pinned=True)
    assert "T3|unpin|t-main" in t3.run("done", "ok").stdout.splitlines()
    assert "T3|unpin|t-main" in t3.run("done", "ok").stdout.splitlines()
    t3.thread("t-main", title="✅ Fix the thing")
    assert "T3|unpin" not in t3.run("done", "ok").stdout
    assert not t3.record("t-main").exists()


def test_a_subagent_with_no_parent_is_its_own_top(t3):
    t3.thread("t-main", orphan=True)
    t3.settings(on_merge=True)
    r = t3.run("guard", AOS_SETTLE_GUARD="pin")
    assert r.returncode == 1, r.stderr
    assert "T3|pin|t-main" in r.stdout.splitlines()



def _report(dir_: Path, summary: str = "ok", **meta: str) -> Path:
    d = dir_ / "sessions" / "2026-11-18"
    d.mkdir(parents=True, exist_ok=True)
    head = "".join(f"{k}: {v}\n" for k, v in {"kind": "session", **meta}.items())
    body = f"## Summary\n{summary}\n\n## Biting\n- [board.py] x\n\n## Worked\n\n## Proposals\n\n## Numbers\n"
    path = d / f"x-{len(list(d.iterdir()))}.md"
    path.write_text(f"---\n{head}ended: 2026-11-18T10:00Z\n---\n\n{body}")
    return path


def test_done_refuses_a_reporting_role_with_no_session_report(t3, tmp_path, monkeypatch):
    t3.thread("t-main")
    monkeypatch.setenv("AOS_SKILL", "pr-coordinator")
    monkeypatch.setenv("AOS_REPORTS_DIR", str(tmp_path / "reports"))
    monkeypatch.delenv("CLAUDE_CODE_SESSION_ID", raising=False)
    r = t3.run("done", "merged", AOS_SESSION_REPORTS="pr-director pr-coordinator", AOS_DONE_SETTLE="yes")
    assert r.returncode == 1, r.stderr
    assert r.stdout.startswith("REPORT|missing|pr-coordinator|") and "T3|" not in r.stdout


def test_done_names_an_unfinished_report_and_what_it_lacks(t3, tmp_path, monkeypatch):
    t3.thread("t-main")
    monkeypatch.setenv("AOS_SKILL", "pr-coordinator")
    monkeypatch.setenv("AOS_REPORTS_DIR", str(tmp_path / "reports"))
    monkeypatch.setenv("CLAUDE_CODE_SESSION_ID", "sess-1")
    path = _report(tmp_path / "reports", summary="", role="pr-coordinator", session="sess-1", thread="t-main")
    r = t3.run("done", "merged", AOS_SESSION_REPORTS="pr-coordinator", AOS_DONE_SETTLE="yes")
    assert r.returncode == 1, r.stderr
    assert r.stdout.splitlines() == [f"REPORT|unfinished|pr-coordinator|{path}|finish it (Summary is empty), then run done again"]


def test_done_passes_once_a_report_names_the_session_or_with_no_session_the_thread(t3, tmp_path, monkeypatch):
    t3.thread("t-main")
    reports = tmp_path / "reports"
    monkeypatch.setenv("AOS_SKILL", "pr-coordinator")
    monkeypatch.setenv("AOS_REPORTS_DIR", str(reports))
    monkeypatch.setenv("CLAUDE_CODE_SESSION_ID", "sess-1")
    _report(reports, role="pr-coordinator", session="sess-1", thread="other")
    r = t3.run("done", "merged", AOS_SESSION_REPORTS="pr-coordinator", AOS_DONE_SETTLE="yes")
    assert r.returncode == 0 and "T3|settle|t-main" in r.stdout, r.stdout + r.stderr
    # With the session known, an earlier sitting's report on the same thread does not count.
    monkeypatch.setenv("CLAUDE_CODE_SESSION_ID", "sess-2")
    _report(reports, role="pr-coordinator", session="sess-9", thread="t-main")
    assert t3.run("done", "merged", AOS_SESSION_REPORTS="pr-coordinator").returncode == 1
    monkeypatch.delenv("CLAUDE_CODE_SESSION_ID")
    assert t3.run("done", "merged", AOS_SESSION_REPORTS="pr-coordinator").returncode == 0


def test_done_reads_a_reports_crash_as_unreadable_not_missing(t3, tmp_path, monkeypatch):
    t3.thread("t-main")
    (tmp_path / "reports" / "sessions" / "2026-11-18" / "a-dir.md").mkdir(parents=True)  # unreadable as a report
    monkeypatch.setenv("AOS_SKILL", "pr-coordinator")
    monkeypatch.setenv("AOS_REPORTS_DIR", str(tmp_path / "reports"))
    monkeypatch.setenv("CLAUDE_CODE_SESSION_ID", "sess-1")
    r = t3.run("done", "merged", AOS_SESSION_REPORTS="pr-coordinator")
    assert r.returncode == 2 and "REPORT|missing" not in r.stdout, r.stdout + r.stderr


def test_done_skips_the_report_check_for_other_roles_and_with_no_report(t3, tmp_path, monkeypatch):
    t3.thread("t-main")
    monkeypatch.setenv("AOS_REPORTS_DIR", str(tmp_path / "reports"))
    monkeypatch.setenv("AOS_SKILL", "pr-implementer")
    assert t3.run("done", "ok", AOS_SESSION_REPORTS="pr-coordinator").returncode == 0
    monkeypatch.setenv("AOS_SKILL", "pr-coordinator")
    assert t3.run("done", "ok", AOS_SESSION_REPORTS="").returncode == 0
    r = t3.run("done", "--no-report", "ok", AOS_SESSION_REPORTS="pr-coordinator")
    assert r.returncode == 0 and r.stdout.startswith("DONE|ok"), r.stdout
