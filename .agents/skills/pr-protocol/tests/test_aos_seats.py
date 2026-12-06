"""aos_seats.py and aos-seat-hook.py: per-role compaction limits under T3."""
from __future__ import annotations

import json
import os
import subprocess
import sys
from pathlib import Path

import pytest

SCRIPTS = Path(__file__).resolve().parents[1] / "scripts"
HOOK = SCRIPTS / "aos-seat-hook.py"
sys.path.insert(0, str(SCRIPTS))
import aos_seats as seats  # noqa: E402


def turn(mid: str, ctx: int, *, out: int = 10, w1: int = 0, w5: int = 0, sidechain: bool = False) -> dict:
    """One assistant line whose input + cache read + cache write add up to `ctx`."""
    write = w1 + w5
    return {
        "type": "assistant",
        "isSidechain": sidechain,
        "message": {
            "id": mid,
            "model": "claude-opus-5-5",
            "usage": {
                "input_tokens": 10,
                "cache_read_input_tokens": ctx - 10 - write,
                "cache_creation_input_tokens": write,
                "cache_creation": {"ephemeral_1h_input_tokens": w1, "ephemeral_5m_input_tokens": w5},
                "output_tokens": out,
            },
        },
    }


def compact(post: int) -> dict:
    return {"type": "system", "subtype": "compact_boundary", "compactMetadata": {"preTokens": 9, "postTokens": post}}


def write_lines(path: Path, entries: list[dict], *, mode: str = "w") -> Path:
    with path.open(mode) as f:
        for e in entries:
            f.write(json.dumps(e) + "\n")
    return path


@pytest.fixture
def env(tmp_path: Path, monkeypatch):
    """Fixture skills with limits, a seats dir, a projects dir, a stub `t3`, a fixture config, a T3 thread."""
    skills = tmp_path / "skills"
    for name, front in {
        "pr-coordinator": 'metadata:\n  aos-compact-at: "1000"\n',
        "pr-implementer": 'metadata:\n  aos-compact-at: "1000"\n',
        "pr-review-owner": 'metadata:\n  aos-compact-at: "2k"\n  aos-compact-max: 2.5k\n',
        "pr-review-subagent": "",
        "pr-protocol": 'metadata:\n  aos-compact-at: "5"\n',
    }.items():
        (skills / name).mkdir(parents=True)
        (skills / name / "SKILL.md").write_text(f"---\nname: {name}\ndescription: x\n{front}---\n\n# {name}\n")
    sends = tmp_path / "t3-sends.log"
    bin_dir = tmp_path / "bin"
    bin_dir.mkdir()
    # A stub `t3`: logs each `t3 thread send <id> <message>`; T3_FAIL=1 makes it fail.
    (bin_dir / "t3").write_text(f'#!/bin/sh\n[ -n "$T3_FAIL" ] && exit 1\nprintf "%s|%s\\n" "$3" "$4" >> "{sends}"\n')
    (bin_dir / "t3").chmod(0o755)
    config = tmp_path / "aos-pr-skills.env"
    config.write_text('AOS_EXPECT_CACHE_TTL="main=1h sub=5m"\n')
    projects = tmp_path / "projects" / "-repo"
    projects.mkdir(parents=True)
    monkeypatch.setenv("AOS_SKILLS_DIR", str(skills))
    monkeypatch.setenv("AOS_SEATS_DIR", str(tmp_path / "seats"))
    monkeypatch.setenv("AOS_PR_SKILLS_ENV", str(config))
    monkeypatch.setenv("CLAUDE_PROJECTS_DIR", str(tmp_path / "projects"))
    monkeypatch.setenv("PATH", f"{bin_dir}{os.pathsep}{os.environ['PATH']}")
    monkeypatch.setenv("T3CODE_THREAD_ID", "kid")
    monkeypatch.setattr(seats, "SKILLS", skills)
    return {"tmp": tmp_path, "sends": sends, "config": config, "projects": projects, "seats": tmp_path / "seats"}


def hook(event: str, payload: dict | str, **env_over: str | None) -> subprocess.CompletedProcess:
    data = payload if isinstance(payload, str) else json.dumps(payload)
    e = {**os.environ, **{k: v for k, v in env_over.items() if v is not None}}
    for k in [k for k, v in env_over.items() if v is None]:
        e.pop(k, None)
    return subprocess.run([sys.executable, str(HOOK), event], input=data, capture_output=True, text=True, timeout=30, env=e)


def sent(env: dict) -> list[str]:
    return env["sends"].read_text().splitlines() if env["sends"].exists() else []


def seat(env: dict, ctx: int, role: str = "pr-coordinator") -> dict:
    """A session s1 at `ctx` that loaded `role` through the Skill tool; returns the hook input base."""
    t = write_lines(env["projects"] / "s1.jsonl", [turn("a", ctx)])
    base = {"session_id": "s1", "transcript_path": str(t), "cwd": str(env["tmp"])}
    assert hook("skill", {**base, "tool_input": {"skill": role}}).returncode == 0
    return base


def notice(out: subprocess.CompletedProcess) -> str:
    return json.loads(out.stdout)["hookSpecificOutput"]["additionalContext"] if out.stdout else ""


def record(env: dict, session: str = "s1") -> dict:
    return json.loads((env["seats"] / f"{session}.json").read_text())


# --- the bar lives in the skill -------------------------------------------


def test_a_skills_compact_point_comes_from_its_frontmatter_metadata(env):
    assert seats.compact_points("pr-coordinator") == (1000, 1500)
    assert seats.compact_points("pr-review-owner") == (2000, 2500)
    assert seats.compact_points("/pr-coordinator") == (1000, 1500)
    assert seats.compact_points("plugin:pr-coordinator") == (1000, 1500)


def test_a_compact_point_reads_tokens_with_a_unit():
    assert [seats.tokens(v) for v in ("200000", "200k", "200K", "1M", "1.5M", " 250k ")] == [
        200_000, 200_000, 200_000, 1_000_000, 1_500_000, 250_000]
    assert [seats.tokens(v) for v in ("", "k", "200 tokens", "-5")] == [None] * 4


def test_a_skill_with_no_compact_point_or_a_support_skill_is_no_role(env):
    assert seats.compact_points("pr-review-subagent") is None
    assert seats.compact_points("pr-protocol") is None  # never a role, whatever it declares
    assert seats.compact_points("pr-nonesuch") is None
    assert seats.compact_points("../etc") is None


def test_every_seat_skill_in_the_bundle_declares_a_compact_point():
    for name in ("pr-director", "pr-coordinator", "pr-implementer", "pr-work-on-issue", "pr-merger", "pr-designer",
                 "pr-review-owner"):  # fmt: skip
        assert seats.compact_points(name, SCRIPTS.parents[1]), name
    assert seats.compact_points("pr-review-subagent", SCRIPTS.parents[1]) is None


# --- reading the transcript -----------------------------------------------


def test_the_context_size_is_the_last_main_thread_turn(tmp_path):
    t = write_lines(tmp_path / "t.jsonl", [turn("a", 500), turn("b", 900), turn("c", 99, sidechain=True)])
    assert seats.context_size(t) == 900


def test_a_compaction_after_the_last_turn_resets_the_size(tmp_path):
    t = write_lines(tmp_path / "t.jsonl", [turn("a", 900_000), compact(14_000)])
    assert seats.context_size(t) == 14_000


def test_the_size_reads_only_the_tail_and_skips_the_cut_line(tmp_path):
    t = write_lines(tmp_path / "t.jsonl", [turn("a", 111)] + [{"type": "user", "pad": "x" * 500}] * 20 + [turn("b", 222)])
    assert seats.context_size(t, tail=2000) == 222
    assert seats.context_size(tmp_path / "missing.jsonl") is None


def test_a_synthetic_or_empty_turn_is_not_a_size(tmp_path):
    synthetic = {"type": "assistant", "message": {"id": "z", "model": "<synthetic>", "usage": {"input_tokens": 0}}}
    empty = {"type": "assistant", "message": {"id": "y", "model": "claude-opus-5-5", "usage": {}}}
    t = write_lines(tmp_path / "t.jsonl", [turn("a", 700), synthetic, empty])
    assert seats.context_size(t) == 700


def test_a_trailing_comment_does_not_hide_the_compact_point(tmp_path):
    d = tmp_path / "pr-x"
    d.mkdir()
    (d / "SKILL.md").write_text("---\nname: pr-x\nmetadata:\n  aos-compact-at: '200k' # the seat's\n"
                                "  aos-compact-max: 320k  # optional\n---\n")  # fmt: skip
    assert seats.compact_points("pr-x", tmp_path) == (200_000, 320_000)


def test_auto_compact_is_off_unless_the_config_turns_it_on():
    assert not seats.auto_compact({})
    assert not seats.auto_compact({"AOS_AUTO_COMPACT": "off"})
    assert seats.auto_compact({"AOS_AUTO_COMPACT": "on"})


# --- the notice -----------------------------------------------------------


def test_the_notice_comes_once_then_after_growth_and_at_every_stop_past_the_max():
    rec = {"compactAt": 200_000, "maxAt": 300_000}
    assert seats.nudge_level(rec, 150_000) is None
    assert seats.nudge_level(rec, 210_000) == "compact"
    assert seats.nudge_level(rec, 230_000) is None
    assert seats.nudge_level(rec, 260_000) == "compact"  # 50k more
    assert seats.nudge_level(rec, 300_000) == "max"
    assert seats.nudge_level(rec, 301_000) == "max"  # the max repeats
    assert seats.nudge_level(rec, 40_000) is None and "nudged" not in rec  # compacted: cleared


def test_the_notice_carries_the_whole_method_every_time():
    rec = {"compactAt": 200_000, "maxAt": 300_000, "role": "pr-coordinator", "thread": "t-1"}
    seats.nudge_level(rec, 238_114)
    text = seats.nudge_text(rec, 238_114, "compact")
    assert "your context is 238k" in text and "compact point for pr-coordinator (200k)" in text
    assert '`t3_thread_send` with `threadId: "t-1"`, `message: "/compact"`, `mode: "queue"`' in text
    assert "`t3 thread send t-1 /compact`" in text and "handoff" in text and "repeat" not in text
    seats.nudge_level(rec, 310_000)
    text = seats.nudge_text(rec, 310_000, "max")
    assert "max for pr-coordinator (300k)" in text and "repeat notice" in text and '`threadId: "t-1"`' in text


# --- the hook -------------------------------------------------------------


def test_a_role_skill_sets_the_role_and_the_stop_hook_gives_the_notice(env):
    base = seat(env, 1200)
    rec = record(env)
    assert (rec["role"], rec["compactAt"], rec["maxAt"], rec["thread"]) == ("pr-coordinator", 1000, 1500, "kid")
    text = notice(hook("stop", base))
    assert "compact point for pr-coordinator (1k)" in text and '`threadId: "kid"`' in text
    assert hook("stop", base).stdout == ""  # once
    assert hook("stop", {**base, "stop_hook_active": True}).stdout == ""
    assert sent(env) == []  # off by default: the hook never sends


def test_a_typed_slash_command_sets_the_role_through_the_expansion_event(env):
    t = write_lines(env["projects"] / "s1.jsonl", [turn("a", 10)])
    base = {"session_id": "s1", "transcript_path": str(t)}
    hook("expansion", {**base, "expansion_type": "slash_command", "command_name": "pr-review-owner", "prompt": "/pr-review-owner"})
    assert (record(env)["role"], record(env)["maxAt"]) == ("pr-review-owner", 2500)


def test_only_a_slash_command_expansion_sets_the_role(env):
    t = write_lines(env["projects"] / "s1.jsonl", [turn("a", 10)])
    base = {"session_id": "s1", "transcript_path": str(t)}
    hook("expansion", {**base, "expansion_type": "other", "command_name": "pr-coordinator"})
    assert not (env["seats"] / "s1.json").exists()
    hook("expansion", {**base, "expansion_type": "slash_command", "command_name": "pr-coordinator"})
    assert record(env)["role"] == "pr-coordinator"


def test_a_support_skill_or_another_skill_does_not_replace_the_role(env):
    base = seat(env, 10, "pr-review-owner")
    for other in ("pr-protocol", "pr-review-subagent", "pr-nonesuch"):
        hook("skill", {**base, "tool_input": {"skill": other}})
    hook("expansion", {**base, "command_name": "pr-status"})
    assert record(env)["role"] == "pr-review-owner"
    hook("skill", {**base, "tool_input": {"skill": "pr-coordinator"}})  # a new role skill: the last one wins
    assert record(env)["role"] == "pr-coordinator"


def test_without_t3_or_in_a_subagent_the_hook_does_nothing(env):
    t = write_lines(env["projects"] / "s1.jsonl", [turn("a", 1200)])
    base = {"session_id": "s1", "transcript_path": str(t)}
    assert hook("skill", {**base, "tool_input": {"skill": "pr-coordinator"}}, T3CODE_THREAD_ID=None).stdout == ""
    assert not env["seats"].exists() or not list(env["seats"].glob("*.json"))
    hook("skill", {**base, "agent_id": "a1", "tool_input": {"skill": "pr-coordinator"}})
    assert not list(env["seats"].glob("*.json")) if env["seats"].exists() else True
    seat(env, 1200)
    assert hook("stop", base, T3CODE_THREAD_ID=None).stdout == ""
    assert hook("stop", {**base, "agent_id": "a1"}).stdout == ""


def test_the_hook_fails_open_and_accepts_retired_events(env):
    assert (hook("stop", "not json").returncode, hook("stop", "not json").stdout) == (0, "")
    for retired in ("prompt", "record", "subagent-stop"):
        assert hook(retired, {"session_id": "s1"}).returncode == 0
    assert hook("nonesuch", {}).returncode == 2


def test_past_the_max_with_auto_compact_on_the_hook_queues_compact_once(env):
    env["config"].write_text('AOS_AUTO_COMPACT="on"\n')
    base = seat(env, 1200)
    hook("stop", base)  # past the compact point: a notice, no send
    assert sent(env) == []
    write_lines(Path(base["transcript_path"]), [turn("b", 1600)], mode="a")
    text = notice(hook("stop", base))
    assert "queued `/compact`" in text and "Do not start new work" in text
    (line,) = sent(env)
    assert line.startswith("kid|/compact aos-seat-hook: context 2k passed pr-coordinator's max 2k.")
    assert record(env)["autoCompacts"] == 1
    write_lines(Path(base["transcript_path"]), [turn("c", 1700)], mode="a")
    assert "queued" not in notice(hook("stop", base))  # once per crossing: the plain max notice
    assert len(sent(env)) == 1
    write_lines(Path(base["transcript_path"]), [compact(300)], mode="a")
    hook("session-compact", base)
    write_lines(Path(base["transcript_path"]), [turn("d", 1600)], mode="a")
    hook("stop", base)  # the first stop after it records the size the summary left, and sends nothing
    assert len(sent(env)) == 1
    write_lines(Path(base["transcript_path"]), [turn("e", 2100)], mode="a")
    hook("stop", base)
    assert len(sent(env)) == 2 and record(env)["autoCompacts"] == 2  # a new crossing after real growth


def test_a_failed_send_falls_back_to_the_notice_and_tries_again(env):
    env["config"].write_text('AOS_AUTO_COMPACT="on"\n')
    base = seat(env, 1600)
    text = notice(hook("stop", base, T3_FAIL="1"))
    assert "queued" not in text and "max for pr-coordinator" in text
    assert "autoQueued" not in record(env) and "autoCompacts" not in record(env)
    hook("stop", base)
    assert len(sent(env)) == 1


def test_pre_compact_and_session_compact_speak_only_for_a_role(env):
    t = write_lines(env["projects"] / "s1.jsonl", [turn("a", 10)])
    base = {"session_id": "s1", "transcript_path": str(t)}
    assert hook("pre-compact", base).stdout == "" and hook("session-compact", base).stdout == ""
    seat(env, 10)
    assert "your role (pr-coordinator)" in hook("pre-compact", base).stdout
    out = json.loads(hook("session-compact", base).stdout)
    assert out["hookSpecificOutput"]["hookEventName"] == "SessionStart"
    assert record(env)["compactions"] == 1


def test_after_a_compaction_the_notice_starts_over(env):
    base = seat(env, 1600)
    assert hook("stop", {**base, "stop_hook_active": True}).stdout == ""  # the loop guard: a max notice repeats
    assert "max for" in notice(hook("stop", base))
    write_lines(Path(base["transcript_path"]), [compact(300)], mode="a")
    hook("session-compact", base)
    assert hook("stop", base).stdout == ""  # 300 is under the compact point
    assert "nudged" not in record(env)


def test_an_old_record_without_a_max_still_gets_its_notice(env):
    base = seat(env, 1600)
    rec = record(env)
    rec.pop("maxAt")
    seats.save(env["seats"] / "s1.json", rec)
    assert "max for pr-coordinator (2k)" in notice(hook("stop", base))


def test_old_records_are_pruned_when_a_role_loads(env):
    env["seats"].mkdir(parents=True)
    old = env["seats"] / "old.json"
    old.write_text("{}")
    os.utime(old, (1, 1))
    seat(env, 10)
    assert not old.exists() and (env["seats"] / "s1.json").exists()


def test_the_stop_hook_waits_briefly_for_a_first_turn_to_be_written(env, monkeypatch, capsys):
    import importlib.util

    spec = importlib.util.spec_from_file_location("aos_seat_hook", HOOK)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    base = seat(env, 1200)
    reads = iter([None, None, 1200])  # the turn's line lands on the third read
    monkeypatch.setattr(mod.seats, "context_size", lambda _t: next(reads))
    monkeypatch.setattr(mod.time, "sleep", lambda _s: None)  # no real wait in a test
    mod.on_stop(base, env["seats"] / "s1.json")
    out = json.loads(capsys.readouterr().out)
    assert "compact point for pr-coordinator" in out["hookSpecificOutput"]["additionalContext"]


def test_a_summary_past_the_max_does_not_start_a_loop_of_compactions(env, monkeypatch):
    env["config"].write_text('AOS_AUTO_COMPACT="on"\n')
    base = seat(env, 60_000)  # limits 1000 / 1500: far past the max
    hook("stop", base)
    assert len(sent(env)) == 1
    write_lines(Path(base["transcript_path"]), [compact(20_000)], mode="a")  # the summary is still past the max
    hook("session-compact", base)
    write_lines(Path(base["transcript_path"]), [turn("b", 20_200)], mode="a")
    assert "max for" in notice(hook("stop", base))  # a notice, and no second send
    assert len(sent(env)) == 1
    write_lines(Path(base["transcript_path"]), [turn("c", 20_700)], mode="a")  # growth of max - compact at (500)
    hook("stop", base)
    assert len(sent(env)) == 2


def test_the_first_stop_after_a_compaction_records_the_size_it_left(env):
    base = seat(env, 1600)
    hook("session-compact", base)  # the boundary line is not written yet: nothing to read
    assert record(env)["postCompact"] == "next-stop"
    write_lines(Path(base["transcript_path"]), [compact(300), turn("b", 400)], mode="a")
    hook("stop", base)
    assert (record(env)["context"], record(env)["postCompact"]) == (400, 400)


def test_no_auto_compact_for_an_implementer_that_handed_off(env):
    env["config"].write_text('AOS_AUTO_COMPACT="on"\n')
    base = seat(env, 1600, "pr-implementer")
    out = hook("stop", {**base, "last_assistant_message": "Ready for review. context=2k over-compact-at"})
    assert sent(env) == [] and "max for" in notice(out)  # the notice, no send
    hook("stop", {**base, "last_assistant_message": "Still building."})
    assert len(sent(env)) == 1


def test_another_role_that_quotes_the_hand_off_line_still_gets_its_auto_compact(env):
    env["config"].write_text('AOS_AUTO_COMPACT="on"\n')
    base = seat(env, 1600, "pr-coordinator")
    hook("stop", {**base, "last_assistant_message": "The implementer stopped: context=210k over-compact-at"})
    assert len(sent(env)) == 1


def test_a_max_at_or_under_the_compact_point_is_ignored(tmp_path):
    for i, mx in enumerate(("200k", "150k")):
        d = tmp_path / f"pr-x{i}"
        d.mkdir()
        (d / "SKILL.md").write_text(f"---\nname: pr-x{i}\nmetadata:\n  aos-compact-at: 200k\n  aos-compact-max: {mx}\n---\n")
        assert seats.compact_points(f"pr-x{i}", tmp_path) == (200_000, 300_000)
