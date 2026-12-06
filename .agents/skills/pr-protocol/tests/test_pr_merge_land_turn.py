"""`pr-merge-land.sh --lane <x>`: the merge-turn renew runs before any write and
decides by board.py's exit code (#2964). No `--lane`: a `merge-turn show` read
that STOPs on a turn another lane holds (#4072)."""
from __future__ import annotations

import time

from merge_land_harness import H0, _result, _status

AS_IS = [_status()]


def _writes(calls):
    return [c for c in calls if c.startswith(("gh pr merge", "gh pr update-branch", "gh pr edit", "tag "))]


def test_a_lost_turn_stops_before_any_write(land):
    proc, out, calls, handoff = land("--lane", "apps", as_is=True, status=AS_IS,
                                     board=(1, "MERGE-TURN|lost|lane=apps|now=lane=platform"))
    assert proc.returncode == 1, out
    assert _result(out).startswith("RESULT: STOP"), out
    assert "MERGE-TURN|lost|lane=apps|now=lane=platform" in _result(out), out
    assert "this run made no write" in _result(out), out
    assert "board merge-turn take --lane apps --renew --prs 7" in calls, calls
    assert not _writes(calls), calls
    assert not [c for c in calls if c.startswith("status")], "the renew runs before step 1"
    assert "STOP" in handoff.read_text()


def test_a_lost_turn_stops_the_bring_forward_path_too(land):
    proc, out, calls, _ = land("--lane", "apps", board=(1, "MERGE-TURN|busy|lane=platform|agent=a|age_m=3|queued=1"))
    assert proc.returncode == 1, out
    assert not _writes(calls), calls


def test_the_exit_code_decides_not_the_text(land):
    # A taken line with exit 1 still stops; exit 2 is INSTRUMENT.
    proc, out, calls, _ = land("--lane", "apps", as_is=True, status=AS_IS,
                               board=(1, "MERGE-TURN|taken|lane=apps"))
    assert proc.returncode == 1, out
    assert not _writes(calls), calls
    proc, out, calls, _ = land("--lane", "apps", as_is=True, status=AS_IS,
                               board=(2, "INSTRUMENT|merge-turn take: OSError: x"))
    assert proc.returncode == 2, out
    assert _result(out).startswith("RESULT: INSTRUMENT") and "INSTRUMENT|merge-turn" in _result(out), out
    assert not _writes(calls), calls


def test_a_taken_turn_lands(land):
    proc, out, calls, _ = land("--lane", "apps", as_is=True, status=AS_IS,
                               board=(0, "MERGE-TURN|taken|lane=apps"))
    assert proc.returncode == 0, out
    renew = calls.index("board merge-turn take --lane apps --renew --prs 7")
    assert renew < calls.index("status"), "the renew runs before step 1"
    assert f"gh pr merge 7 --merge --match-head-commit {H0}" in calls, calls


HELD_B = "MERGE-TURN|held|lane=b|agent=co-b[r|m:e]@box|thread=T-b|prs=9|age_m=3|stale=no"


def test_a_lane_run_stops_while_another_lane_holds_the_turn(land):
    # Lane b holds the turn: board.py's renew for lane a answers `lost`, exit 1.
    proc, out, calls, _ = land("--lane", "a", as_is=True, status=AS_IS,
                               board=(1, "MERGE-TURN|lost|lane=a|now=lane=b"))
    assert proc.returncode == 1, out
    assert _result(out).startswith("RESULT: STOP"), out
    assert not _writes(calls), calls


def test_no_lane_stops_while_a_lane_holds_the_turn(land):
    proc, out, calls, handoff = land(as_is=True, status=AS_IS, board=(0, HELD_B + "|free=no"))
    assert proc.returncode == 1, out
    assert _result(out).startswith("RESULT: STOP"), out
    assert "another lane holds the merge turn" in _result(out) and "lane=b" in _result(out), out
    assert "this run made no write" in _result(out), out
    assert "board merge-turn show" in calls, calls
    assert not [c for c in calls if c.startswith("board merge-turn take")], "no --lane never takes"
    assert not _writes(calls), calls
    assert not [c for c in calls if c.startswith("status")], "the read runs before step 1"
    assert "STOP" in handoff.read_text()


def test_no_lane_stops_on_the_bring_forward_path_too(land):
    proc, out, calls, _ = land(board=(0, HELD_B + "|free=no"))
    assert proc.returncode == 1, out
    assert not _writes(calls), calls


def test_no_lane_lands_on_a_free_turn(land):
    proc, out, calls, _ = land(as_is=True, status=AS_IS, board=(0, "MERGE-TURN|free\nMERGE-QUEUE|none"))
    assert proc.returncode == 0, out
    assert calls.index("board merge-turn show") < calls.index("status"), "the read runs before step 1"
    assert f"gh pr merge 7 --merge --match-head-commit {H0}" in calls, calls


def test_no_lane_lands_on_a_stale_or_freed_turn(land):
    for line in (HELD_B.replace("stale=no", "stale=yes") + "|free=yes", HELD_B + "|free=yes"):
        proc, out, calls, _ = land(as_is=True, status=AS_IS, board=(0, line))
        assert proc.returncode == 0, out
        assert f"gh pr merge 7 --merge --match-head-commit {H0}" in calls, calls


def test_no_lane_unreadable_show_is_instrument(land):
    for board in ((2, "INSTRUMENT|merge-turn show: OSError: x"), (0, "MERGE-TURN|taken|lane=x")):
        proc, out, calls, _ = land(as_is=True, status=AS_IS, board=board)
        assert proc.returncode == 2, out
        assert _result(out).startswith("RESULT: INSTRUMENT"), out
        assert board[1] in _result(out), "the RESULT line names the cause"
        assert not _writes(calls), calls


def test_lane_without_a_value_is_misinvoked(land):
    proc, out, calls, handoff = land("--lane", as_is=True, status=AS_IS)
    assert proc.returncode == 2, out
    assert "--lane takes a lane name" in _result(out)
    assert not [c for c in calls if c.startswith(("board ", "gh pr merge"))], calls
    assert not handoff.exists(), "a misinvocation is no batch outcome"


def test_lane_never_takes_the_next_flag_as_its_value(land):
    proc, out, calls, handoff = land("--lane", "--resume", as_is=True, status=AS_IS)
    assert proc.returncode == 2, out
    assert "--lane takes a lane name" in _result(out), out
    assert not [c for c in calls if c.startswith(("board ", "gh pr merge"))], calls
    assert not handoff.exists(), "a misinvocation is no batch outcome"


def test_gate_never_takes_the_next_flag_as_its_command(land):
    proc, out, calls, handoff = land("--gate", "--resume", as_is=True, status=AS_IS)
    assert proc.returncode == 2, out
    assert "--gate takes a command" in _result(out), out
    assert not [c for c in calls if c.startswith("gh pr merge")], calls
    assert not handoff.exists(), "a misinvocation is no batch outcome"


QUEUED_B = "MERGE-QUEUE|1|lane=b|agent=co-b[r|m:e]@box|prs=9|age_m=2"


def test_no_lane_stops_on_a_free_turn_while_a_lane_is_queued(land):
    # `show` never settles: a free turn passes to the queue's head only on the
    # next take, so a no-lane run must not jump the queued lane (#4107).
    for turn in ("MERGE-TURN|free", HELD_B + "|free=yes"):
        proc, out, calls, handoff = land(as_is=True, status=AS_IS, board=(0, f"{turn}\n{QUEUED_B}"))
        assert proc.returncode == 1, out
        assert _result(out).startswith("RESULT: STOP"), out
        assert "another lane waits in the merge-turn queue" in _result(out) and "lane=b" in _result(out), out
        assert "this run made no write" in _result(out), out
        assert not [c for c in calls if c.startswith("board merge-turn take")], "no --lane never takes"
        assert not _writes(calls), calls
        assert not [c for c in calls if c.startswith("status")], "the read runs before step 1"
        assert "STOP" in handoff.read_text()


def test_no_lane_lands_on_a_freed_turn_with_an_empty_queue(land):
    proc, out, calls, _ = land(as_is=True, status=AS_IS, board=(0, HELD_B + "|free=yes\nMERGE-QUEUE|none"))
    assert proc.returncode == 0, out
    assert f"gh pr merge 7 --merge --match-head-commit {H0}" in calls, calls


def test_no_lane_stops_while_main_is_marked_red(land):
    # #31: a run with no --lane holds no turn to carry --main-red-fix.
    red = "MAIN-RED|set|agent=dir-1[pr-director|m:e]@box|age_m=7|note=run 9"
    proc, out, calls, _ = land(as_is=True, status=AS_IS, board=(0, f"MERGE-TURN|free\nMERGE-QUEUE|none\n{red}"))
    assert proc.returncode == 1, out
    assert "main is marked red" in _result(out) and "age_m=7" in _result(out), out
    assert not [c for c in calls if c.startswith(("status", "gh pr merge"))], calls


# ── #39: the mark is read again just before the merge ──
RED_REFUSAL = "MERGE-TURN|queued|head=none|queued=1|main=red"


def test_a_lane_whose_renew_is_refused_before_the_merge_merges_nothing(land):
    proc, out, calls, _ = land("--lane", "apps", status=[_status(), _status(head="b" * 40, ci="SUCCESS")],
                               board=(0, "MERGE-TURN|taken|lane=apps"), board_late=(1, RED_REFUSAL))
    assert proc.returncode == 1, out
    assert "nothing merged" in _result(out) and RED_REFUSAL in _result(out), out
    assert len([c for c in calls if c == "board merge-turn take --lane apps --renew --prs 7"]) == 2, calls
    assert not [c for c in calls if c.startswith("gh pr merge")], calls
    # The label comes off on this STOP, after the CI run it started.
    assert calls.index("gh pr edit 7 --remove-label ci-signoff") > calls.index("gh pr edit 7 --add-label ci-signoff"), calls


def test_no_lane_stops_on_a_mark_set_during_the_run(land):
    red = "MERGE-TURN|free\nMAIN-RED|set|agent=dir[pr-director|m:e]@box|age_m=0|note=run 9"
    proc, out, calls, _ = land(as_is=True, status=AS_IS, board_late=(0, red))
    assert proc.returncode == 1, out
    assert "main was marked red during this run" in _result(out) and "nothing merged" in _result(out), out
    assert not [c for c in calls if c.startswith("gh pr merge")], calls


def test_a_broken_renew_before_the_merge_is_instrument(land):
    proc, out, calls, _ = land("--lane", "apps", as_is=True, status=AS_IS,
                               board=(0, "MERGE-TURN|taken|lane=apps"), board_late=(2, "INSTRUMENT|merge-turn: x"))
    assert proc.returncode == 2, out
    assert "before the merge" in _result(out), out
    assert not [c for c in calls if c.startswith("gh pr merge")], calls


# ── #41: with no --lane, step 5b runs step T's whole read again ──
def test_no_lane_stops_when_a_lane_took_the_turn_during_the_run(land):
    proc, out, calls, _ = land(as_is=True, status=AS_IS, board=(0, "MERGE-TURN|free\nMERGE-QUEUE|none"),
                               board_late=(0, HELD_B + "|free=no\nMERGE-QUEUE|none"))
    assert proc.returncode == 1, out
    assert "took the merge turn during this run" in _result(out) and "nothing merged" in _result(out), out
    assert not [c for c in calls if c.startswith("gh pr merge")], calls


def test_no_lane_stops_when_a_lane_queued_during_the_run(land):
    proc, out, calls, _ = land(as_is=True, status=AS_IS, board=(0, "MERGE-TURN|free\nMERGE-QUEUE|none"),
                               board_late=(0, f"MERGE-TURN|free\n{QUEUED_B}"))
    assert proc.returncode == 1, out
    assert "joined the merge-turn queue" in _result(out) and "nothing merged" in _result(out), out
    assert not [c for c in calls if c.startswith("gh pr merge")], calls


def test_no_lane_show_with_no_turn_line_before_the_merge_is_instrument(land):
    proc, out, calls, _ = land(as_is=True, status=AS_IS, board=(0, "MERGE-TURN|free\nMERGE-QUEUE|none"),
                               board_late=(0, "MERGE-QUEUE|none"))
    assert proc.returncode == 2, out
    assert "no turn line before the merge" in _result(out), out
    assert not [c for c in calls if c.startswith("gh pr merge")], calls


def test_a_main_red_requeue_before_the_merge_says_queued_not_lost(land):
    proc, out, calls, _ = land("--lane", "apps", as_is=True, status=AS_IS,
                               board=(0, "MERGE-TURN|taken|lane=apps"), board_late=(1, RED_REFUSAL))
    assert proc.returncode == 1, out
    assert "queued again" in _result(out) and "not this lane's" not in _result(out), out


def test_a_lost_turn_before_the_merge_still_says_lost(land):
    lost = "MERGE-TURN|lost|lane=apps|now=lane=b"
    proc, out, calls, _ = land("--lane", "apps", as_is=True, status=AS_IS,
                               board=(0, "MERGE-TURN|taken|lane=apps"), board_late=(1, lost))
    assert proc.returncode == 1, out
    assert "not this lane's any more" in _result(out) and lost in _result(out), out


def _beats(tmp_path):
    p = tmp_path / "calls.log.beats"
    return p.read_text().splitlines() if p.exists() else []


def test_a_lane_run_beats_each_step_and_marks_done_on_exit(land, tmp_path):
    # #47: the lane's land record says the run is alive, and when it ended.
    proc, out, calls, _ = land("--lane", "apps", as_is=True, status=AS_IS, board=(0, "MERGE-TURN|taken|lane=apps"))
    assert proc.returncode == 0, out
    beats = _beats(tmp_path)
    assert beats[0] == "merge-turn beat --lane apps --prs 7 --step T", beats
    assert "merge-turn beat --lane apps --prs 7 --step 6" in beats, beats
    assert beats[-1].endswith("--done 0"), beats
    assert not [c for c in calls if "beat" in c], "a beat is no turn read"


def test_a_stop_after_the_take_marks_done_with_its_code(land, tmp_path):
    proc, out, _, _ = land("--lane", "apps", as_is=True, status=[_status(ready="no open findings")],
                           board=(0, "MERGE-TURN|taken|lane=apps"))
    assert proc.returncode == 1, out
    assert _beats(tmp_path)[-1].endswith("--done 1"), _beats(tmp_path)


def test_no_beat_without_the_turn_or_without_a_lane(land, tmp_path):
    land("--lane", "apps", as_is=True, status=AS_IS, board=(1, "MERGE-TURN|lost|lane=apps|now=free"))
    assert _beats(tmp_path) == []
    land(as_is=True, status=AS_IS, board=(0, "MERGE-TURN|free"))
    assert _beats(tmp_path) == []


def test_the_ticker_beats_a_long_step_and_dies_with_a_killed_run(land, tmp_path):
    # A slow verify (step 4) stands in for a gate. Killed with no trap (the
    # harness settling the thread): no done mark, and the ticker stops.
    import os
    import signal
    import subprocess
    import time

    slow = tmp_path / "slow-verify"
    slow.write_text("#!/usr/bin/env bash\nsleep 30\n")
    slow.chmod(0o755)
    captured = {}
    real_run = subprocess.run

    def popen_instead(cmd, **kw):
        kw.pop("capture_output", None)
        kw.pop("text", None)
        env = dict(kw.pop("env"), PR_MERGE_BEAT_S="0.1")
        captured["p"] = subprocess.Popen(cmd, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                         start_new_session=False, **kw)
        return subprocess.CompletedProcess(cmd, 0, "", "")

    subprocess.run = popen_instead
    try:
        land("--lane", "apps", board=(0, "MERGE-TURN|taken|lane=apps"), verify_cmd=str(slow),
             status=[_status(), _status()])
    finally:
        subprocess.run = real_run
    p = captured["p"]
    deadline = time.time() + 20
    while time.time() < deadline and sum("--step 4" in b for b in _beats(tmp_path)) < 3:
        time.sleep(0.1)
    assert sum("--step 4" in b for b in _beats(tmp_path)) >= 3, _beats(tmp_path)
    os.kill(p.pid, signal.SIGKILL)
    p.wait()
    time.sleep(0.5)
    n = len(_beats(tmp_path))
    time.sleep(0.5)
    assert len(_beats(tmp_path)) == n, "the ticker stopped with its parent"
    assert not [b for b in _beats(tmp_path) if "--done" in b]
    subprocess.run(["pkill", "-f", str(slow)], check=False)


def test_no_ticker_beat_lands_after_the_done_mark(land, tmp_path, monkeypatch):
    # #58 review: a beat in flight when the run ends must not overwrite the
    # done mark. A late beat reads as a live run, and a release under it is refused.
    monkeypatch.setenv("PR_MERGE_BEAT_S", "0.05")
    monkeypatch.setenv("FAKE_BEAT_SLEEP", "0.3")
    proc, out, calls, _ = land("--lane", "apps", as_is=True, status=AS_IS)
    assert proc.returncode == 0, out
    time.sleep(0.6)  # long enough for an orphaned beat to land
    beats = (tmp_path / "calls.log.beats").read_text().splitlines()
    assert beats and "--done 0" in beats[-1], beats


# ── #61: a mark set during the run does not stop the PR that is its named fix ──
RED_41 = "MAIN-RED|set|agent=dir[pr-director|m:e]@box|age_m=0|issue=41|note=run 9"
RED_99 = "MAIN-RED|set|agent=dir[pr-director|m:e]@box|age_m=0|issue=99|note=run 9"
RENEW = "board merge-turn take --lane apps --renew --prs 7"


def test_a_lane_whose_pr_closes_the_red_issue_renews_as_the_fix_and_lands(land):
    # The PR closes #41 (the harness body); the mark names #41.
    proc, out, calls, _ = land("--lane", "apps", as_is=True, status=AS_IS,
                               board=(0, "MERGE-TURN|taken|lane=apps"), board_late=(0, "MERGE-TURN|taken|lane=apps"),
                               red=(0, RED_41))
    assert proc.returncode == 0, out
    assert "main-red show" in " ".join(calls), calls
    assert calls.count(f"{RENEW} --main-red-fix") == 1, calls
    assert calls.index("board main-red show") < calls.index(f"{RENEW} --main-red-fix"), calls
    assert "this PR closes it" in out and "#41" in out, out
    assert [c for c in calls if c.startswith("gh pr merge")], calls


def test_a_lane_whose_pr_closes_another_issue_renews_without_the_flag(land):
    for red in (RED_99, "MAIN-RED|set|agent=dir[pr-director|m:e]@box|age_m=0|note=run 9", "MAIN-RED|clear"):
        proc, out, calls, _ = land("--lane", "apps", as_is=True, status=AS_IS,
                                   board=(0, "MERGE-TURN|taken|lane=apps"), board_late=(1, RED_REFUSAL),
                                   red=(0, red))
        assert proc.returncode == 1, out
        assert "main was marked red during this run" in _result(out), out
        assert not [c for c in calls if "--main-red-fix" in c], calls
        assert not [c for c in calls if c.startswith("gh pr merge")], calls


def test_a_broken_mark_read_before_the_merge_is_instrument(land):
    proc, out, calls, _ = land("--lane", "apps", as_is=True, status=AS_IS,
                               board=(0, "MERGE-TURN|taken|lane=apps"), red=(2, "INSTRUMENT|x"))
    assert proc.returncode == 2, out
    assert "main-red show" in _result(out), out
    assert not [c for c in calls if c.startswith("gh pr merge")], calls


def test_no_lane_lands_the_named_fix_on_a_mark_set_during_the_run(land):
    proc, out, calls, _ = land(as_is=True, status=AS_IS, board_late=(0, f"MERGE-TURN|free\n{RED_41}"))
    assert proc.returncode == 0, out
    assert "the land goes on as the fix" in out, out
    assert [c for c in calls if c.startswith("gh pr merge")], calls


def test_no_lane_stops_on_a_mark_whose_issue_this_pr_does_not_close(land):
    proc, out, calls, _ = land(as_is=True, status=AS_IS, board_late=(0, f"MERGE-TURN|free\n{RED_99}"))
    assert proc.returncode == 1, out
    assert "main was marked red during this run" in _result(out), out
    assert not [c for c in calls if c.startswith("gh pr merge")], calls
