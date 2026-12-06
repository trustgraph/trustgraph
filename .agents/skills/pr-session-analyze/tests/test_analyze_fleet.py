"""analyze_fleet.py: finds a repo's transcripts across checkouts and counts each message once."""

from __future__ import annotations

import json
import os
import subprocess

import pytest
import sys
from datetime import datetime, timezone
from pathlib import Path

SCRIPT = Path(__file__).resolve().parents[1] / "scripts" / "analyze_fleet.py"


def _write(path: Path, entries: list[dict]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("\n".join(json.dumps(e) for e in entries) + "\n")


def _turn(mid: str, ts: str, skill: str | None = None, tool: dict | None = None, **usage: int) -> dict:
    u = {"input_tokens": 0, "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0, "output_tokens": 0} | usage
    e = {"type": "assistant", "timestamp": ts, "promptCacheRequested": "5m",
         "message": {"id": mid, "model": "claude-x", "usage": u, "content": [tool or {"type": "text", "text": "."}]}}
    if skill:
        e["attributionSkill"] = skill
    return e


def _run(repo: Path, projects: Path) -> subprocess.CompletedProcess:
    env = {**os.environ, "CLAUDE_PROJECTS_DIR": str(projects)}
    return subprocess.run([sys.executable, str(SCRIPT), "--repo", str(repo), "--since", "2026-11-18T00:00Z",
                           "--until", "2026-11-19T00:00Z", "--jobs", "1"], env=env, capture_output=True, text=True)  # fmt: skip


def _repo(tmp_path: Path) -> tuple[Path, Path, str]:
    repo = tmp_path / "work" / "myrepo"
    repo.mkdir(parents=True)
    subprocess.run(["git", "init", "-q", str(repo)], check=True)
    return repo, tmp_path / "projects", str(repo.resolve()).replace("/", "-").replace(".", "-")


def test_digest_spans_worktrees_dedupes_usage_and_flags_a_cache_rebuild(tmp_path: Path):
    repo, projects, own = _repo(tmp_path)
    bash = {"type": "tool_use", "id": "b1", "name": "Bash", "input": {"command": "cd x && sed -n 1,9p docs/A.md"}}
    grep = {"type": "tool_use", "id": "b2", "name": "Bash", "input": {"command": "grep -n nothing docs/A.md"}}
    _write(projects / own / "s1.jsonl", [
        {"type": "custom-title", "customTitle": "PR Coordinator: Lane: Dev"},
        _turn("m1", "2026-11-18T01:00:00Z", "pr-coordinator", bash, output_tokens=10, cache_read_input_tokens=90),
        _turn("m1", "2026-11-18T01:00:00Z", "pr-coordinator", output_tokens=10, cache_read_input_tokens=90),
        {"type": "user", "timestamp": "2026-11-18T01:00:05Z", "message": {"content": [
            {"type": "tool_result", "tool_use_id": "b1", "is_error": True, "content": "Exit code 2\nsed: no such file"}]}},
        _turn("m2", "2026-11-18T01:20:00Z", "pr-coordinator", grep, output_tokens=5, cache_creation_input_tokens=40_000),
        {"type": "user", "timestamp": "2026-11-18T01:20:01Z", "message": {"content": [
            {"type": "tool_result", "tool_use_id": "b2", "is_error": True, "content": "Exit code 1"}]}},
        _turn("m3", "2026-11-19T00:00:00Z", "pr-coordinator", output_tokens=500),  # the window's end is not in it
    ])  # fmt: skip
    _write(projects / (own + "--claude-worktrees-x") / "s2.jsonl", [_turn("m9", "2026-11-18T02:00:00Z", output_tokens=1)])
    _write(projects / "-home-u--t3-worktrees-myrepo-abc" / "s4.jsonl", [_turn("m7", "2026-11-18T02:00:00Z", output_tokens=2)])
    _write(projects / "-elsewhere" / "s3.jsonl", [_turn("m8", "2026-11-18T02:00:00Z", output_tokens=999)])
    r = _run(repo, projects)
    assert r.returncode == 0, r.stderr
    out = r.stdout
    assert "Sessions: 3," in out and "output 18" in out, out
    assert "| pr-coordinator | 1 |" in out
    assert "Cache rebuilds (a write of 30k+ after a gap past the TTL): 1," in out
    assert "## Failing tool calls (1;" in out and "| Bash | sed | 2 | 1 | sed: no such file |" in out, out
    assert "| x/docs/A.md | 1 | 1 |" in out


def test_a_parent_idle_in_the_window_keeps_its_in_window_subagent(tmp_path: Path):
    repo, projects, own = _repo(tmp_path)
    parent = projects / own / "s1.jsonl"
    _write(parent, [_turn("m1", "2026-11-17T20:00:00Z", output_tokens=100)])
    sub = parent.with_suffix("") / "subagents" / "agent-a1.jsonl"
    _write(sub, [_turn("m2", "2026-11-18T03:00:00Z", output_tokens=7)])
    sub.with_suffix(".meta.json").write_text(json.dumps({"agentType": "general-purpose", "description": "round 1"}))
    old = datetime(2026, 11, 17, 20, tzinfo=timezone.utc).timestamp()
    os.utime(parent, (old, old))
    os.utime(sub, (old + 7 * 3600,) * 2)
    r = _run(repo, projects)
    assert r.returncode == 0, r.stdout + r.stderr
    assert "output 7" in r.stdout and "| sub:pr-review-subagent | 1 |" in r.stdout, r.stdout


def _whole():
    import importlib.util

    sys.path.insert(0, str(SCRIPT.parent))
    spec = importlib.util.spec_from_file_location("analyze_fleet", SCRIPT)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def test_whole_suites_counts_each_bare_heavy_recipe_and_nothing_quoted():
    af = _whole()
    heavy = {"test", "test-runtime", "test-gates", "test-related"}
    chained = "(just test-runtime > /tmp/rt.log 2>&1; TEST_NIGHTLY_ONLY=all just test-gates > /tmp/g.log 2>&1)"
    assert af.whole_suites(chained, heavy) == ["test-runtime", "test-gates (nightly=all)"]
    assert af.whole_suites("timeout 590 just test-related > /tmp/x.log 2>&1", heavy) == ["test-related"]
    for targeted in ("just test-runtime tests/ops/x.py", 'just test-gates "$T"/a.py', "just test-runtime $F",
                     "pgrep -fa 'just test-runtime|just test-gates'", "cat > b.md <<'EOF'\njust test\nEOF\n"):  # fmt: skip
        assert af.whole_suites(targeted, heavy) == [], targeted


def test_broker_section_reads_usage_json_and_names_local_runs(tmp_path: Path, monkeypatch):
    sys.path.insert(0, str(SCRIPT.parent))
    import broker_usage
    from datetime import datetime, timezone

    repo = tmp_path / "r"
    subprocess.run(["git", "init", "-q", str(repo)], check=True)
    subprocess.run(["git", "-C", str(repo), "remote", "add", "origin", "git@github.com:me/r.git"], check=True)
    wt = str(tmp_path / "wt")
    usage = {"today": {"day": "2026-11-18", "boxHours": 5, "target": 4}, "runs": [
        {"startedAt": "2026-11-18T10:00:00Z", "suite": "test-runtime", "shape": "whole", "where": "local",
         "boatWhy": "boat did not start", "exitCode": 0, "cpuMin": 30, "secs": 600, "worktree": wt,
         "steer": {"checks": [{"check": "sameTree", "mode": "log"}, {"check": "budget", "mode": "advise"}]}},
        {"startedAt": "2026-11-17T10:00:00Z", "suite": "old", "shape": "whole", "where": "boat"}]}  # fmt: skip
    bindir = tmp_path / "bin"
    bindir.mkdir()
    (bindir / "test-broker").write_text(f"#!/bin/sh\n[ \"$6 $7\" = '--repo me/r' ] || exit 9\ncat <<'J'\n{json.dumps(usage)}\nJ\n")
    (bindir / "test-broker").chmod(0o755)
    monkeypatch.setenv("PATH", f"{bindir}:{os.environ['PATH']}")
    recs = [{"cwd": wt + "/sub", "turns": 5, "role": "pr-implementer", "title": "impl #1", "description": "",
             "session": "s", "subagents": []},
            {"cwd": wt + "0", "turns": 50, "role": "other", "title": "a sibling tree", "description": "",
             "session": "t", "subagents": []}]  # fmt: skip
    since = datetime(2026, 11, 18, tzinfo=timezone.utc)
    out = "\n".join(broker_usage.section(repo, since, datetime(2026, 11, 19, tzinfo=timezone.utc), recs, 10,
                                         _whole().table))  # fmt: skip
    assert "Runs: 1 (remote 0, local 1, advised 0)" in out, out
    assert "boat did not start 1" in out and "sameTree 1" in out and "budget" not in out
    assert "| wt | 1 | pr-implementer: impl #1 |" in out


def test_whole_suites_reads_a_quoted_path_a_variable_or_k_as_narrowed():
    af = _whole()
    heavy = {"test-runtime", "test-gates"}
    for cmd in ('just test-runtime "tests/x.py::test_y"', 'just test-runtime "$F"', "just test-runtime -k name",
                'PYTEST_ADDOPTS="-k job" just test-runtime', 'just test-runtime "-k foo"', "just test-runtime '-kfoo'",
                "just test-runtime -kfoo", 'just test-runtime "-x -k foo"'):  # fmt: skip
        assert af.whole_suites(cmd, heavy) == [], cmd
    assert af.whole_suites('just test-runtime 2>&1 | grep -E "PASS|FAIL"', heavy) == ["test-runtime"]
    # A -k that belongs to another command narrows nothing.
    assert af.whole_suites("timeout -k 5 600 just test-runtime", heavy) == ["test-runtime"]
    assert af.whole_suites("just test-gates 2>&1 | sort -k 2", heavy) == ["test-gates"]
    assert af.whole_suites("timeout --signal=KILL 10m just test-gates", heavy) == ["test-gates"]


def test_analyze_transcripts_counts_a_message_once(tmp_path: Path):
    sys.path.insert(0, str(SCRIPT.parent))
    import importlib.util
    from datetime import datetime, timezone

    spec = importlib.util.spec_from_file_location("analyze_transcripts", SCRIPT.parent / "analyze_transcripts.py")
    at = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(at)
    f = tmp_path / "s.jsonl"
    _write(f, [_turn("m1", "2026-11-18T01:00:00Z", output_tokens=10), _turn("m1", "2026-11-18T01:00:00Z", output_tokens=10)])
    totals = at.Totals()
    at.parse_transcript(f, datetime(2026, 11, 18, tzinfo=timezone.utc), datetime(2026, 11, 19, tzinfo=timezone.utc),
                        tool_bucket="b", totals=totals)  # fmt: skip
    assert totals.grand_total() == 10


def test_locate_finds_a_session_by_prefix_in_any_project_dir(tmp_path: Path, monkeypatch):
    import importlib

    monkeypatch.setenv("CLAUDE_PROJECTS_DIR", str(tmp_path))
    for d, sid in (("-a", "abcdef12-0000"), ("-b", "abc99999-1111")):
        (tmp_path / d).mkdir()
        (tmp_path / d / f"{sid}.jsonl").write_text("")
    sys.path.insert(0, str(SCRIPT.parent))
    import _lib

    lib = importlib.reload(_lib)
    assert lib.locate("abcdef", None) == (tmp_path / "-a", "abcdef12-0000")
    with pytest.raises(SystemExit, match="names 2 sessions"):
        lib.locate("abc", None)


def test_analyze_transcripts_reads_every_checkout_of_the_repo(tmp_path: Path):
    repo, projects, own = _repo(tmp_path)
    _write(projects / own / "s1.jsonl", [_turn("m1", "2026-11-18T01:00:00Z", output_tokens=3)])
    _write(projects / "-home-u--t3-worktrees-myrepo-abc" / "s2.jsonl", [_turn("m2", "2026-11-18T02:00:00Z", output_tokens=4)])
    _write(projects / "-elsewhere" / "s3.jsonl", [_turn("m3", "2026-11-18T02:00:00Z", output_tokens=999)])
    r = subprocess.run([sys.executable, str(SCRIPT.parent / "analyze_transcripts.py"), "--repo", str(repo),
                        "--since", "2026-11-18", "--until", "2026-11-18"], cwd=tmp_path,
                       env={**os.environ, "CLAUDE_PROJECTS_DIR": str(projects)}, capture_output=True, text=True)  # fmt: skip
    assert r.returncode == 0, r.stderr
    assert "Sessions in range: 2" in r.stdout and "Total tokens (input + cache_read + cache_creation + output): 7" in r.stdout


def test_analyze_transcripts_outside_a_checkout_says_so(tmp_path: Path):
    r = subprocess.run([sys.executable, str(SCRIPT.parent / "analyze_transcripts.py"), "--repo", str(tmp_path)],
                       capture_output=True, text=True)  # fmt: skip
    assert r.returncode == 1 and "not inside a git checkout" in r.stderr and "Traceback" not in r.stderr


def test_seat_bars_counts_peaks_past_each_role_skills_compact_point_and_ttl_drift():
    sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
    import analyze_fleet

    def rec(role: str, peak: int, ttl: dict, sub_ttl: dict | None = None) -> dict:
        return {"role": role, "peak_context": peak, "ttl": ttl,
                "subagents": [{"ttl": sub_ttl}] if sub_ttl else []}  # fmt: skip

    recs = [rec("pr-coordinator", 150_000, {"1h": 9}), rec("pr-coordinator", 250_000, {"1h": 9}),
            rec("pr-coordinator", 450_000, {"5m": 3, "1h": 1}, {"1h": 2}), rec("other", 900_000, {})]  # fmt: skip
    out = "\n".join(analyze_fleet.seat_bars(recs, {"main": "1h", "sub": "5m"}))
    assert "| pr-coordinator | 200.0k | 3 | 2 | 1 | 250.0k | 450.0k |" in out
    assert "other" not in out.split("Cache TTL")[0]
    assert "main=5m in 1 session(s), sub=1h in 1 session(s)." in out
    assert analyze_fleet.seat_bars([], {})[-1].endswith("(unset): none.")


def test_seat_bars_counts_compactions_by_who_started_them():
    sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
    import analyze_fleet

    recs = [{"role": "x", "peak_context": 1, "subagents": [], "compact_by": {"auto": 2, "manual": 3, "hook": 1}},
            {"role": "x", "peak_context": 1, "subagents": []}]  # fmt: skip
    out = "\n".join(analyze_fleet.seat_bars(recs, {}))
    assert "Compactions: 2 by the harness (its window), 2 by a seat or the director, 1 queued by the seat hook" in out


def test_the_transcript_reader_tells_a_hook_compaction_from_the_harnesss(tmp_path):
    sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "pr-protocol" / "scripts"))
    import aos_transcripts as tx

    def boundary(trigger: str) -> dict:
        return {"type": "system", "subtype": "compact_boundary", "compactMetadata": {"trigger": trigger, "preTokens": 9}}

    cmd = "<command-name>/compact</command-name>\n<command-message>compact</command-message>\n<command-args>{}</command-args>"
    caveat = {"type": "user", "message": {"content": "<local-command-caveat>The command below was run directly</local-command-caveat>"}}
    summary = {"type": "user", "message": {"content": "This session is being continued from a previous conversation"}}

    def compaction(trigger: str, args: str | None) -> list[dict]:
        """In the order Claude Code writes them: the boundary, the summary, then the /compact command line."""
        out = [boundary(trigger), summary]
        return out + ([caveat, {"type": "user", "message": {"content": cmd.format(args)}}] if args is not None else [])

    lines = (compaction("manual", "aos-seat-hook: context 310k passed x's max 300k.")  # the hook's
             # a hook /compact that failed: its command line, but no boundary before it, so not a second one
             + [caveat, {"type": "user", "message": {"content": cmd.format("aos-seat-hook: context 312k passed x's max 300k.")}}]
             + compaction("manual", "")  # a seat's own /compact
             + compaction("auto", None)  # the harness, at its window: no command line
             # a hook /compact that never ran (the session ended first): no boundary before it, not counted
             + [{"type": "user", "message": {"content": cmd.format("aos-seat-hook: context 320k passed x's max 300k.")}}])  # fmt: skip
    t = tmp_path / "s.jsonl"
    t.write_text("".join(json.dumps(e) + "\n" for e in lines))
    assert dict(tx.read_stats(t).compact_by) == {"hook": 1, "manual": 2, "auto": 1}


def test_the_digest_names_a_read_in_an_aos_worktree_root_tree_by_its_repo_path(tmp_path: Path):
    # analyze_fleet.py hands the repo's AOS_WORKTREE_ROOT to the reader, so a tree under `trees/` reads as the repo.
    repo, projects, own = _repo(tmp_path)
    cfg = tmp_path / "cfg.env"
    cfg.write_text('AOS_WORKTREE_ROOT="trees"\n')
    read = {"type": "tool_use", "id": "r1", "name": "Read", "input": {"file_path": f"{repo.resolve()}/trees/x/docs/a.md"}}
    _write(projects / (own + "-trees-x") / "s1.jsonl", [_turn("m1", "2026-11-18T01:00:00Z", None, read, output_tokens=1)])
    env = {**os.environ, "CLAUDE_PROJECTS_DIR": str(projects), "AOS_PR_SKILLS_ENV": str(cfg)}
    r = subprocess.run([sys.executable, str(SCRIPT), "--repo", str(repo), "--since", "2026-11-18T00:00Z",
                        "--until", "2026-11-19T00:00Z", "--jobs", "1"], env=env, capture_output=True, text=True)  # fmt: skip
    assert r.returncode == 0, r.stderr
    assert "| docs/a.md | 1 | 1 |" in r.stdout, r.stdout
