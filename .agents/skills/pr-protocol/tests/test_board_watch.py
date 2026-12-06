"""`board.py watch`: the director's model-free clock."""
from __future__ import annotations

import fcntl
import json
import os
import subprocess
import sys
import threading
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parent))
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))

from test_board import World, act, board_issue, label, lines  # noqa: E402

# board_core reads the config when imported, and this import runs at
# collection, before the conftest's fixture names the fixture config.
_named = os.environ.get("AOS_PR_SKILLS_ENV")
os.environ["AOS_PR_SKILLS_ENV"] = str(Path(__file__).with_name("fixture.aos-pr-skills.env"))
try:
    import board_watch  # noqa: E402
finally:
    if _named is None:
        del os.environ["AOS_PR_SKILLS_ENV"]
    else:
        os.environ["AOS_PR_SKILLS_ENV"] = _named

FAST = ("--poll", "0", "--settle", "0")
DIR = "dir-1[r|m:e]@box"


@pytest.fixture
def world(tmp_path):
    w = World(tmp_path)
    w.data["comments"]["500"] = [act(1, "director-claim", "t3: thread=T-dir")]
    w.data["labels"] = ["lane:a"]
    return w


def sweep_script(world: World, text: str, then: dict | None = None, at_call: int = 2) -> str:
    """A pr-sweep.sh stub that logs the state file it was given, and from call
    `at_call` on writes `then` as the world, so the next reading sees it."""
    counter = world.tmp / "sweep-calls"
    nxt = world.tmp / "world-next.json"
    if then is not None:
        nxt.write_text(json.dumps(then))
    p = world.tmp / "sweep-watch.sh"
    p.write_text(
        "#!/usr/bin/env bash\n"
        f'n=$(( $(cat "{counter}" 2>/dev/null || echo 0) + 1 )); echo "$n" > "{counter}"\n'
        f'echo "$AOS_SWEEP_STATE" >> "{world.tmp}/sweep-states"\n'
        f'if [ -f "{nxt}" ] && [ "$n" -ge {at_call} ]; then cp "{nxt}" "$FAKE_WORLD"; fi\n'
        f"cat <<'EOF'\n{text}\nEOF\n"
    )
    return str(p)


def watch(world: World, *args, env=None, now="2026-11-13T22:00:00Z"):
    base = {"AOS_AGENT": DIR, "T3CODE_THREAD_ID": "T-dir", "CLAUDE_CODE_SESSION_ID": "S-1"}
    base.update(env or {})
    return world.run("watch", *FAST, *args, env=base, now=now)


# ── the fingerprint ──────────────────────────────────────────────────────────


def test_normalize_strips_clocks_and_counts():
    n = board_watch.normalize
    assert n("BOARD|500|opened=2026-11-13|rotate=no|director=d|thread=T|heartbeat_m=3|live=yes") == (
        "BOARD|500|rotate=no|director=d|thread=T"
    )
    assert n("LANE|a|coordinator=c|thread=T-a|in_flight=20|queued=2|BUSY") == "LANE|a|coordinator=c|thread=T-a|BUSY"
    assert n("NEW|7|some title") == "NEW|7"
    assert n("UNLANED|7|P2|t") == "UNLANED|7"
    assert n("ORPHAN|9|age_m=12|t") == "ORPHAN|9|young"
    assert n("ORPHAN|9|age_m=31|t") == "ORPHAN|9|due"
    assert n("STALL|20|REVIEW|lane=a|flag_age_m=31|lane_busy=no") == "STALL|20|REVIEW|lane=a|lane_busy=no"
    assert n("STALL|20|REVIEW|lane=a|flag_age_m=95|lane_busy=yes") == "STALL|20|REVIEW|lane=a|lane_busy=yes|long"
    assert n("MERGE-TURN|held|lane=a|agent=x|thread=T|prs=1|age_m=4|stale=no") == (
        "MERGE-TURN|held|lane=a|agent=x|thread=T|prs=1|stale=no"
    )
    assert n("COLLIDE|20|21|x|lanes=a,b|files=3,4") == "COLLIDE|20|21"
    assert n("FLAG|20|READY|lane=a|flag_age_m=3") is None
    assert n("MARK|9") is None
    assert n("  body text") is None


def test_fingerprint_wakes_on_others_acts_only():
    sweep = [
        "EVENT|5|lane-report|lane=a|agent=coord[r|m:e]@box",
        f"EVENT|6|directive|lane=a|agent={DIR}",
        f"EVENT|7|lane-report|lane=a|agent={DIR}",
        "EVENT|8|register|lane=b|agent=coord-b[r|m:e]@box",
        "  followups: none",
    ]
    _, events = board_watch.fingerprint(sweep, DIR)
    assert events == ["EVENT|5|lane-report|lane=a|agent=coord[r|m:e]@box"]


# ── the loop ─────────────────────────────────────────────────────────────────


def test_quiet_board_arms_then_beats(world):
    proc = watch(world, "--max-polls", "2", env={"AOS_PR_SWEEP_SH": sweep_script(world, "PR|20|QUIET|x")})
    assert proc.returncode == 0, proc.stderr
    assert lines(proc, "WATCH-ARMED")[0].startswith("WATCH-ARMED|poll_s=0.0|max_m=45")
    assert lines(proc, "WATCH-HEARTBEAT")
    assert not lines(proc, "WATCH-CHANGE")


def _board_config(world: World) -> dict:
    """A config that names a project board, and a sync stub that logs each run."""
    config = world.tmp / "board.aos-pr-skills.env"
    fixture = Path(__file__).with_name("fixture.aos-pr-skills.env")
    config.write_text(fixture.read_text() + 'AOS_PROJECT="acme/2"\n')
    stub = world.tmp / "project.sh"
    stub.write_text(f'#!/usr/bin/env bash\necho "$*" >> "{world.tmp}/syncs"\n'
                    '[ -z "${FAIL_SYNC:-}" ] || { echo "INSTRUMENT|graphql: rate limited"; exit 2; }\n')
    stub.chmod(0o755)
    return {"AOS_PR_SKILLS_ENV": str(config), "AOS_PROJECT_PY": str(stub),
            "AOS_PR_SWEEP_SH": sweep_script(world, "PR|20|QUIET|x")}


def test_the_watch_syncs_the_board_at_most_once_per_interval(world):
    proc = watch(world, "--max-polls", "3", env=_board_config(world))
    assert proc.returncode == 0, proc.stderr
    assert (world.tmp / "syncs").read_text().splitlines() == ["sync"]
    assert not lines(proc, "WATCH-CHANGE")
    proc = watch(world, "--max-polls", "1", env=_board_config(world), now="2026-11-13T22:05:00Z")
    assert (world.tmp / "syncs").read_text().splitlines() == ["sync", "sync"]


def test_a_failed_sync_is_news_but_never_stops_the_watch(world):
    proc = watch(world, "--max-polls", "2", env={**_board_config(world), "FAIL_SYNC": "1"})
    assert proc.returncode == 0, proc.stderr
    assert lines(proc, "WATCH-ERROR") == ["WATCH-ERROR|board-sync|exit 2|INSTRUMENT|graphql: rate limited"]
    assert lines(proc, "WATCH-HEARTBEAT")


def test_no_board_means_no_sync(world):
    env = _board_config(world)
    env.pop("AOS_PR_SKILLS_ENV")
    watch(world, "--max-polls", "2", env=env)
    assert not (world.tmp / "syncs").exists()


def test_new_lane_report_wakes_with_its_header(world):
    later = json.loads(json.dumps(world.data))
    later["comments"]["500"].append(act(30, "lane-report", "followups: #9", agent="coord", lane="a"))
    proc = watch(world, "--max-polls", "5", env={"AOS_PR_SWEEP_SH": sweep_script(world, "", then=later)})
    assert proc.returncode == 0, proc.stderr
    assert lines(proc, "WATCH-CHANGE") == ["WATCH-CHANGE|1"]
    assert lines(proc, "EVENT") == ["EVENT|30|lane-report|lane=a|agent=coord[r|m:e]@box"]


def test_acts_the_director_acked_or_posted_do_not_wake(world):
    world.data["comments"]["500"].append(act(30, "lane-report", "x", agent="coord", lane="a"))
    later = json.loads(json.dumps(world.data))
    later["comments"]["500"].append(act(31, "directive", "take #9", agent="dir-1", lane="a"))
    later["comments"]["500"].append(act(32, "lane-report", "followups: #9", agent="dir-1", lane="director"))
    (world.home / "board").mkdir(parents=True, exist_ok=True)
    (world.home / "board" / "state-director.json").write_text(json.dumps({"last_id": 30}))
    proc = watch(world, "--max-polls", "4", env={"AOS_PR_SWEEP_SH": sweep_script(world, "", then=later)})
    assert not lines(proc, "WATCH-CHANGE"), proc.stdout
    assert lines(proc, "WATCH-HEARTBEAT")


def test_a_new_issue_wakes_and_a_lane_queue_count_does_not(world):
    world.data["open_issues"] = [{"number": 40, "title": "q", "labels": label("ready", "lane:a", "P2"),
                                  "createdAt": "2026-11-13T20:00:00Z", "assignees": []}]
    later = json.loads(json.dumps(world.data))
    later["open_issues"].append({"number": 41, "title": "q2", "labels": label("ready", "lane:a", "P2"),
                                 "createdAt": "2026-11-13T20:00:00Z", "assignees": []})
    proc = watch(world, "--max-polls", "4", env={"AOS_PR_SWEEP_SH": sweep_script(world, "", then=later)})
    assert not lines(proc, "WATCH-CHANGE"), proc.stdout  # queued=1 -> queued=2 is the director's own act
    later["open_issues"].append({"number": 42, "title": "fresh", "labels": [],
                                 "createdAt": "2026-11-13T21:00:00Z", "assignees": []})
    (world.tmp / "sweep-calls").unlink()
    proc = watch(world, "--max-polls", "4", env={"AOS_PR_SWEEP_SH": sweep_script(world, "", then=later)})
    assert lines(proc, "WATCH-CHANGE") == ["WATCH-CHANGE|1"]
    assert "+NEW|42" in proc.stdout.splitlines()


def test_flag_clocks_are_shared_across_runs(world):
    world.data["open_prs"] = [{"number": 20, "title": "p", "isDraft": False, "labels": label("lane:a"),
                               "body": "", "createdAt": "2026-11-13T20:00:00Z"}]
    script = sweep_script(world, "PR|20|REVIEW|ready=-")
    first = watch(world, "--max-polls", "1", env={"AOS_PR_SWEEP_SH": script}, now="2026-11-13T22:00:00Z")
    assert lines(first, "WATCH-HEARTBEAT")
    # The clock is shared: the second run starts from the first run's first-seen time.
    clocks = json.loads((world.home / "board" / "state-clocks.json").read_text())
    assert clocks["flags"]["20"][0] == "REVIEW"
    later = watch(world, "--max-polls", "1", env={"AOS_PR_SWEEP_SH": script}, now="2026-11-13T22:31:00Z")
    assert lines(later, "WATCH-ARMED") and not lines(later, "WATCH-CHANGE")
    clocks = json.loads((world.home / "board" / "state-clocks.json").read_text())
    assert clocks["flags"]["20"] == ["REVIEW", "2026-11-13T22:00:00Z"]
    # The director's sweep reads the same clock.
    assert lines(world.run("sweep", now="2026-11-13T22:31:00Z", env={"AOS_PR_SWEEP_SH": script}), "STALL") == [
        "STALL|20|REVIEW|lane=a|flag_age_m=31|lane_busy=no"]


def test_the_watch_keeps_its_own_sweep_state_and_never_acks(world):
    (world.home / "board").mkdir(parents=True, exist_ok=True)
    director = world.home / "board" / "state-director.json"
    director.write_text(json.dumps({"last_id": 0}))
    watch(world, "--max-polls", "1", env={"AOS_PR_SWEEP_SH": sweep_script(world, "")})
    assert json.loads(director.read_text()) == {"last_id": 0}
    states = (world.tmp / "sweep-states").read_text().split()
    assert states and all(s.endswith("pr-sweep-watch.state") for s in states)


def test_a_newer_claim_from_another_thread_stops_the_watch(world):
    world.data["comments"]["500"].append(act(2, "director-claim", "t3: thread=T-other", agent="dir-2"))
    proc = watch(world, "--max-polls", "3", env={"AOS_PR_SWEEP_SH": sweep_script(world, "")})
    assert proc.returncode == 5
    assert lines(proc, "WATCH-CLAIM") == ["WATCH-CLAIM|T-other"]


def test_two_failed_readings_exit_3(world):
    proc = watch(world, "--max-polls", "5", env={"AOS_PR_SWEEP_SH": sweep_script(world, "WATCH-ERROR jq-failed")})
    assert proc.returncode == 3
    assert len(lines(proc, "WATCH-ERROR")) == 2


def test_a_failed_primary_guard_on_a_good_forge_read_is_no_error(world):
    line = "WATCH-ERROR primary-dirty-failed rc=2 PRIMARY|ERROR|boom"
    proc = watch(world, "--max-polls", "3", env={"AOS_PR_SWEEP_SH": sweep_script(world, line)})
    assert proc.returncode == 0
    assert lines(proc, "WATCH-ERROR") == []


def test_one_watch_at_a_time(world):
    (world.home / "board").mkdir(parents=True, exist_ok=True)
    (world.home / "board" / "watch.json").write_text(json.dumps({"pid": 999999, "session": "S-0"}))
    with open(world.home / "board" / "watch.lock", "a+") as f:
        fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
        busy = watch(world, "--max-polls", "1", env={"AOS_PR_SWEEP_SH": sweep_script(world, "")})
        assert busy.returncode == 4
        assert lines(busy, "WATCH-BUSY")[0].startswith("WATCH-BUSY|pid=999999|session=S-0")
        status = world.run("watch", "--status")
        assert lines(status, "WATCH-RUNNING")
    status = world.run("watch", "--status")
    assert status.stdout.strip() == "WATCH-NONE"


def test_beats_only_for_a_director_that_touched_the_board(world):
    world.data["issues"]["500"] = board_issue(beat="2026-11-13T21:30:00Z")
    script = sweep_script(world, "")
    watch(world, "--max-polls", "1", env={"AOS_PR_SWEEP_SH": script})
    assert not [w for w in world.writes() if "edit" in w], "no stamp: the watch must not beat"
    (world.home / "board" / "director-alive").write_text("2026-11-13T21:55:00Z\n")
    watch(world, "--max-polls", "1", env={"AOS_PR_SWEEP_SH": script})
    edits = [w for w in world.writes() if "edit" in w]
    assert len(edits) == 1 and "heartbeat=2026-11-13T22:00:00Z" in edits[0]["body"]


def test_sweep_and_ack_stamp_the_director(world):
    world.run("sweep")
    stamp = world.home / "board" / "director-alive"
    assert stamp.read_text().strip() == "2026-11-13T22:00:00Z"
    stamp.unlink()
    world.run("ack", "5")
    assert stamp.exists()


def test_settle_reports_a_burst_as_one_change(world):
    one = json.loads(json.dumps(world.data))
    one["comments"]["500"].append(act(30, "lane-report", "x", agent="coord", lane="a"))
    two = json.loads(json.dumps(one))
    two["comments"]["500"].append(act(31, "design-done", "#9", agent="des"))
    (world.tmp / "world-two.json").write_text(json.dumps(two))
    script = sweep_script(world, "", then=one)
    # From the third pr-sweep call on, the world holds the second act too.
    text = Path(script).read_text().replace(
        "cat <<'EOF'", f'if [ "$n" -ge 3 ]; then cp "{world.tmp}/world-two.json" "$FAKE_WORLD"; fi\ncat <<\'EOF\'')
    Path(script).write_text(text)
    proc = world.run("watch", "--poll", "0", "--settle", "0.01", "--max-polls", "6",
                     env={"AOS_AGENT": DIR, "T3CODE_THREAD_ID": "T-dir", "AOS_PR_SWEEP_SH": script})
    assert lines(proc, "WATCH-CHANGE") == ["WATCH-CHANGE|2"], proc.stdout


def test_takeover_stops_the_running_watch(world):
    script = sweep_script(world, "")
    (world.tmp / "world.json").write_text(json.dumps(world.data))
    env = os.environ.copy()
    env.update(PATH=f"{world.bin}:{env['PATH']}", FAKE_WORLD=str(world.tmp / "world.json"),
               FAKE_LOG=str(world.log), AOS_BOARD_HOME=str(world.home), AOS_BOARD_NOW="2026-11-13T22:00:00Z",
               GH_REPO="acme/w", TZ="UTC", AOS_PR_SWEEP_SH=script, AOS_COLLISION_SH=str(world.tmp / "collide.sh"),
               T3CODE_THREAD_ID="T-dir", CLAUDE_CODE_SESSION_ID="S-old")
    world.stub("collide.sh", "")
    first = subprocess.Popen([sys.executable, str(Path(__file__).resolve().parents[1] / "scripts" / "board.py"),
                              "watch", "--poll", "30"], env=env, stdout=subprocess.PIPE, text=True, cwd=world.tmp)
    _wait_armed(first)
    second = watch(world, "--takeover", "--max-polls", "1", env={"AOS_PR_SWEEP_SH": script,
                                                                   "CLAUDE_CODE_SESSION_ID": "S-new"})
    out, _ = first.communicate(timeout=20)
    assert first.returncode == 6 and "WATCH-STOPPED|signal=15" in out
    assert second.returncode == 0 and lines(second, "WATCH-HEARTBEAT")


def start_watch(world: World, script: str, *args) -> subprocess.Popen:
    (world.tmp / "world.json").write_text(json.dumps(world.data))
    world.stub("collide.sh", "")
    env = os.environ.copy()
    env.update(PATH=f"{world.bin}:{env['PATH']}", FAKE_WORLD=str(world.tmp / "world.json"),
               FAKE_LOG=str(world.log), AOS_BOARD_HOME=str(world.home), AOS_BOARD_NOW="2026-11-13T22:00:00Z",
               GH_REPO="acme/w", TZ="UTC", AOS_PR_SWEEP_SH=script, AOS_COLLISION_SH=str(world.tmp / "collide.sh"),
               T3CODE_THREAD_ID="T-dir", AOS_AGENT=DIR)
    proc = subprocess.Popen([sys.executable, str(Path(__file__).resolve().parents[1] / "scripts" / "board.py"),
                             "watch", *args], env=env, stdout=subprocess.PIPE, text=True, cwd=world.tmp)
    _wait_armed(proc)
    return proc


def _wait_armed(proc: subprocess.Popen, limit_s: float = 20) -> None:
    """Block until the watch prints WATCH-ARMED: its lock and holder file are written and its baseline is in.
    No sleep (#3642): a reader thread waits on the pipe; the test waits on its event, up to `limit_s`."""
    armed = threading.Event()

    def read() -> None:
        for line in proc.stdout:
            if line.startswith("WATCH-ARMED"):
                armed.set()
                return

    threading.Thread(target=read, daemon=True).start()
    if not armed.wait(limit_s):
        proc.kill()
        raise AssertionError("the watch never armed")


def _queue_lane_a(world: World) -> None:
    """The director's own act: it queues #40 for lane a (IDLE -> UNSEATED)."""
    world.data["open_issues"] = [{"number": 40, "title": "q", "labels": label("ready", "lane:a", "P2"),
                                  "createdAt": "2026-11-13T20:00:00Z", "assignees": []}]
    (world.tmp / "world.json").write_text(json.dumps(world.data))


@pytest.mark.parametrize("rebased", [True, False])
def test_rebase_absorbs_the_directors_own_acts_without_an_exit(world, rebased):
    proc = start_watch(world, sweep_script(world, ""), "--poll", "1", "--settle", "3", "--max-polls", "8")
    _queue_lane_a(world)
    if rebased:
        assert lines(world.run("watch", "--rebase"), "WATCH-REBASED")
    out, _ = proc.communicate(timeout=40)
    if rebased:
        assert "WATCH-CHANGE" not in out and "WATCH-HEARTBEAT" in out, out
    else:
        assert "+LANE|a|coordinator=none|thread=none|UNSEATED" in out, out


def test_rebase_with_no_watch_says_none(world):
    assert world.run("watch", "--rebase").stdout.strip() == "WATCH-NONE"


def test_a_failed_read_keeps_the_flag_clocks(world):
    world.data["open_prs"] = [{"number": 20, "title": "p", "isDraft": False, "labels": label("lane:a"),
                               "body": "", "createdAt": "2026-11-13T20:00:00Z"}]
    world.sweep_out = "PR|20|REVIEW|ready=-"
    world.run("sweep", now="2026-11-13T22:00:00Z")
    world.sweep_out = "WATCH-ERROR gh-down"
    world.run("sweep", now="2026-11-13T22:10:00Z")
    clocks = json.loads((world.home / "board" / "state-clocks.json").read_text())
    assert clocks["flags"]["20"] == ["REVIEW", "2026-11-13T22:00:00Z"]


def test_old_director_clocks_migrate_for_the_watch_too(world):
    world.data["open_prs"] = [{"number": 20, "title": "p", "isDraft": False, "labels": label("lane:a"),
                               "body": "", "createdAt": "2026-11-13T20:00:00Z"}]
    (world.home / "board").mkdir(parents=True, exist_ok=True)
    (world.home / "board" / "state-director.json").write_text(
        json.dumps({"last_id": 0, "flags": {"20": ["REVIEW", "2026-11-13T21:00:00Z"]}}))
    watch(world, "--max-polls", "1", env={"AOS_PR_SWEEP_SH": sweep_script(world, "PR|20|REVIEW|ready=-")})
    clocks = json.loads((world.home / "board" / "state-clocks.json").read_text())
    assert clocks["flags"]["20"] == ["REVIEW", "2026-11-13T21:00:00Z"]


def test_the_collision_matrix_is_cached_by_heads_and_only_when_whole(world):
    world.data["open_prs"] = [
        {"number": 20, "title": "p", "isDraft": False, "labels": label("lane:a"), "body": "",
         "createdAt": "2026-11-13T20:00:00Z", "headRefOid": "aaa"},
        {"number": 21, "title": "q", "isDraft": False, "labels": label("lane:b"), "body": "",
         "createdAt": "2026-11-13T20:00:00Z", "headRefOid": "bbb"},
    ]
    calls = world.tmp / "collide-calls"
    def collide(body):
        p = world.tmp / "collide.sh"
        p.write_text(f"#!/usr/bin/env bash\necho x >> '{calls}'\ncat <<'EOF'\n{body}\nEOF\n")
    collide("FILES|20|3\nFILES|21|4\nCOLLIDE|20|21|x")
    script = sweep_script(world, "")
    watch(world, "--max-polls", "3", env={"AOS_PR_SWEEP_SH": script})
    assert len(calls.read_text().split()) == 1
    calls.unlink()
    collide("FILES|20|3\nCOLLIDE|20|21|x")  # 21's files read failed
    (world.home / "board" / "state-watch.json").unlink()
    watch(world, "--max-polls", "3", env={"AOS_PR_SWEEP_SH": script})
    assert len(calls.read_text().split()) == 3


def test_a_lane_whose_queue_runs_low_wakes_once_not_per_count():
    assert board_watch.normalize("QUEUE-LOW|a|queued=1") == board_watch.normalize("QUEUE-LOW|a|queued=0")
    assert board_watch.normalize("QUEUE-LOW|a|queued=0") == "QUEUE-LOW|a"


def test_a_merge_turn_stall_wakes_once_not_each_minute():
    # #47: idle_m grows each sweep; the stall is one wake.
    n = board_watch.normalize
    assert n("STALL|merge-turn|LAND-NONE|lane=a|pr=none|step=none|idle_m=20") == (
        n("STALL|merge-turn|LAND-NONE|lane=a|pr=none|step=none|idle_m=31")
    )
    assert n("STALL|merge-turn|LAND-DONE|lane=a|pr=20|step=7|idle_m=20") == "STALL|merge-turn|LAND-DONE|lane=a|pr=20|step=7"
