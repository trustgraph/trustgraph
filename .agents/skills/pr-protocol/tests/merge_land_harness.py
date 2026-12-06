"""The `pr-merge-land.sh` harness: fakes on PATH, the `land` fixture, and the readers of its output."""
from __future__ import annotations

import json
import os
import subprocess
import sys
from pathlib import Path

import pytest

SKILL = Path(__file__).resolve().parents[1]
SCRIPT = SKILL / "scripts" / "pr-merge-land.sh"

H0 = "a" * 40   # the signoff head, and the head before the bring-forward
H1 = "b" * 40   # the head update-branch makes
MAIN = "c" * 40  # main's tip, the second parent of H1

FAKE_GH = f"#!{sys.executable}\n" + r'''import json, os, sys
args = sys.argv[1:]
state_path = os.environ["FAKE_GH_STATE"]
state = json.load(open(state_path))
with open(os.environ["FAKE_LOG"], "a") as log:
    log.write("gh " + " ".join(args) + "\n")
def save(): json.dump(state, open(state_path, "w"))
if args[:2] == ["repo", "view"] and "defaultBranchRef" in " ".join(args):
    sys.stdout.write(state.get("default_branch", "main")); sys.exit(0)
if args[:2] == ["repo", "view"]:
    sys.stdout.write("acme/widgets"); sys.exit(0)
if args[:2] == ["pr", "view"] and "labels" in args:
    sys.stdout.write("ci-signoff" if state.get("labeled") else ""); sys.exit(0)
if args[:2] == ["pr", "view"] and "headRefOid" in " ".join(args) and "state" not in " ".join(args):
    sys.stdout.write(state["head"]); sys.exit(0)
if args[:2] == ["pr", "view"] and "mergeable" in args:
    # GitHub's conflict read on the as-is path; a list, one answer per read.
    seq = state.get("mergeable", ["MERGEABLE"])
    if seq == ["error"]:
        sys.stderr.write("fake gh: HTTP 502\n"); sys.exit(1)
    m = seq.pop(0) if len(seq) > 1 else seq[0]
    state["mergeable"] = seq; save()
    sys.stdout.write(m); sys.exit(0)
if args[:2] == ["pr", "view"] and "body" in " ".join(args):
    # The closing-link read before the merge (lib/closing-links.sh).
    # `links` is one answer per read; a re-save moves to `links_after_resave`.
    seq = state["links"]
    links = seq.pop(0) if len(seq) > 1 else seq[0]
    state["links"] = seq; save()
    if links == "error":
        sys.stderr.write("fake gh: HTTP 502\n"); sys.exit(1)
    sys.stdout.write(json.dumps({"baseRefName": state.get("pr_base", "main"), "body": state["body"],
                                 "closingIssuesReferences": [{"number": n} for n in links]}))
    sys.exit(0)
if args[:2] == ["pr", "view"] and "baseRefName" in " ".join(args):
    sys.stdout.write(state.get("pr_base", "main")); sys.exit(0)
if args[:2] == ["pr", "view"]:
    sys.stdout.write(json.dumps(state["after"])); sys.exit(0)
if args[:2] == ["pr", "update-branch"]:
    step = state["update"].pop(0) if len(state["update"]) > 1 else state["update"][0]
    if step.get("moves"):
        state["head"] = step["moves"]
    save()
    (sys.stdout if step["rc"] == 0 else sys.stderr).write(step["out"] + "\n")
    sys.exit(step["rc"])
if args[:2] == ["pr", "edit"]:
    if "--add-label" in args: state["labeled"] = True
    if "--remove-label" in args: state["labeled"] = False
    if "--body-file" in args:
        state["resaved"] = state.get("resaved", 0) + 1
        if state.get("links_after_resave") is not None:
            state["links"] = state["links_after_resave"]
    save(); sys.exit(0)
if args[:2] == ["pr", "merge"]:
    # THE PIN IS ENFORCED HERE, so every landing test fails if the script
    # stops naming the head it verified — not only the one test that asserts
    # the argv. `moves_before_merge` is the race the pin exists for.
    if state.get("moves_before_merge"):
        state["head"] = state["moves_before_merge"]; save()
    # A REFUSED MERGE DID NOT MERGE. Without this the refusal was absorbed at
    # step 7: a non-zero `gh pr merge` skips the "exited 0 but the forge says"
    # instrument, and a static `after` still reported MERGED — so 8 of the 12
    # landing tests LANDed with no pin at all and only the argv assertion
    # noticed. Un-landing the PR here is what makes every landing test a test
    # of the pin.
    def refuse(msg):
        state["after"] = {"state": "OPEN", "mergeCommit": None,
                          "closingIssuesReferences": []}
        save(); sys.stderr.write(msg + "\n"); sys.exit(1)
    if "--match-head-commit" not in args:
        refuse("fake gh: merge without --match-head-commit")
    if args[args.index("--match-head-commit") + 1] != state["head"]:
        refuse("Pull request Head sha does not match the expected value")
    sys.exit(state.get("merge_rc", 0))
if args[:2] == ["issue", "view"]:
    # A list is one answer per read: GitHub closes a linked issue a few seconds after the merge.
    seq = state["issues"].get(args[2], "OPEN")
    if isinstance(seq, list):
        s = seq.pop(0) if len(seq) > 1 else seq[0]
        state["issues"][args[2]] = seq; save()
    else:
        s = seq
    sys.stdout.write(s); sys.exit(0)
if args[:2] == ["run", "view"]:
    sys.stdout.write(state.get("log_failed", "")); sys.exit(0)
if args[:2] == ["run", "rerun"]:
    state["reran"] = state.get("reran", 0) + 1; save(); sys.exit(0)
if args[:1] == ["api"]:
    jq = args[args.index("--jq") + 1] if "--jq" in args else ""
    if "/actions/runs?" in args[1] and "created_at" in jq:
        # Unfinished runs created since the label went on; a list, one per poll.
        seq = state.get("arrived", [0])
        n = seq.pop(0) if len(seq) > 1 else seq[0]
        state["arrived"] = seq; save()
        sys.stdout.write(str(n)); sys.exit(0)
    if "/actions/runs?" in args[1] and "completed" in jq:
        # How many runs on the head have not completed; a list, one per poll.
        seq = state.get("unfinished", [0])
        if seq == ["error"]:
            sys.stderr.write("fake gh: HTTP 502\n"); sys.exit(1)
        n = seq.pop(0) if len(seq) > 1 else seq[0]
        state["unfinished"] = seq; save()
        sys.stdout.write(str(n)); sys.exit(0)
    if "/actions/runs?" in args[1] and "workflow_runs" in jq and "failure" in jq:
        # The newest FAILED run on the head, for the setup-red read.
        sys.stdout.write(state.get("red_run", "")); sys.exit(0)
    if "/actions/runs/" in args[1] and "/jobs" in args[1]:
        # One `{"s": [...]}` line per failed required job: its failed steps.
        steps = state.get("failed_steps", [])
        sys.stdout.write(json.dumps({"s": steps}) if steps else ""); sys.exit(0)
    if "/actions/runs?" in args[1]:
        # `.total_count` on a head_sha query: how many workflow runs that
        # exact head has. A list, so a test can make the push's run appear
        # only on the Nth poll.
        seq = state.get("runs", [1])
        n = seq.pop(0) if len(seq) > 1 else seq[0]
        state["runs"] = seq; save()
        sys.stdout.write(str(n)); sys.exit(0)
    if "/commits/" in args[1]:
        sys.stdout.write(" ".join(state["parents"].get(args[1].rsplit("/", 1)[1], []))); sys.exit(0)
    if args[1].endswith("/files"):
        # The files the PR changes, one row per file, a rename's old path after a tab.
        # A dict is a rename: its `previous_filename` prints only when the
        # script's --jq asks for it, as the real filter would.
        jq = args[args.index("--jq") + 1] if "--jq" in args else ""
        rows = []
        for f in state.get("files", []):
            if isinstance(f, str):
                rows.append(f)
                continue
            names = [f["filename"]]
            if "previous_filename" in jq and f.get("previous_filename"):
                names.append(f["previous_filename"])
            rows.append("\t".join(names) if "join" in jq else "\n".join(names))
        sys.stdout.write("\n".join(rows)); sys.exit(0)
    if "/compare/" in args[1]:
        jq = args[args.index("--jq") + 1] if "--jq" in args else ""
        if "files" in jq:
            # What the base gained since the head's merge base (the as-is gate):
            # one row per file, a rename's old path after a tab, as `join` gives.
            # `main_delta` is one list for every range; a dict answers by range
            # (`<sha>...main`, "*" for the rest).
            delta = state.get("main_delta", [])
            if isinstance(delta, dict):
                key = args[1].split("/compare/", 1)[1]
                delta = delta.get(key, delta.get("*", []))
            if delta == "FAIL":
                sys.stderr.write("HTTP 502: Bad Gateway\n"); sys.exit(1)
            if delta == "NOFILES":
                # An answer with no `files` array: a filter that demands one errors, as jq would.
                if "error(" in jq:
                    sys.stderr.write("no files list in the compare answer\n"); sys.exit(1)
                sys.exit(0)
            rows = []
            for f in delta:
                if isinstance(f, str):
                    rows.append(f)
                    continue
                names = [f["filename"]] + ([f["previous_filename"]] if f.get("previous_filename") else [])
                rows.append("\t".join(names) if "join" in jq else "\n".join(names))
            sys.stdout.write("\n".join(rows)); sys.exit(0)
        # `compare` is one answer for every range; a dict answers by range
        # (`main...<sha>`, "*" for the rest); a list answers in turn and repeats its last.
        ans = state.get("compare", "ahead")
        if isinstance(ans, dict):
            key = args[1].split("/compare/", 1)[1]
            ans = ans.get(key, ans.get("*", "ahead"))
        if isinstance(ans, list):
            ans = ans.pop(0) if len(ans) > 1 else ans[0]
            save()
        sys.stdout.write(ans); sys.exit(0)
sys.stderr.write("fake gh: unhandled " + " ".join(args) + "\n"); sys.exit(1)
'''

FAKE_STATUS = f"#!{sys.executable}\n" + r'''import json, os, sys
answers = json.load(open(os.environ["FAKE_STATUS"]))
counter = os.environ["FAKE_STATUS"] + ".n"
n = int(open(counter).read()) if os.path.exists(counter) else 0
open(counter, "w").write(str(n + 1))
a = answers[min(n, len(answers) - 1)]
with open(os.environ["FAKE_LOG"], "a") as log:
    log.write(" ".join(["status"] + sys.argv[2:]) + "\n")
if a.get("head") is not None:
    print("HEAD: %s OPEN" % a["head"])
if a.get("notes", "none") is not None:
    print("NOTES: %s" % a["notes"])
print("SIGNOFF: label=%s tag=10 head=%s state=%s ci=%s checks=[%s] jobs=%s"
      % ("yes" if n else "no", a["signoff_head"], a.get("state", "CURRENT"), a["ci"],
         a.get("checks", "x"), a.get("jobs", "1")))
print("READY: %s" % a["ready"])
sys.stderr.write(a.get("stderr", ""))
sys.exit(a.get("rc", 0))
'''

FAKE_TAG = f"#!{sys.executable}\n" + r'''import os, sys
body = open(sys.argv[sys.argv.index("--body-file") + 1]).read().strip()
with open(os.environ["FAKE_LOG"], "a") as log:
    log.write("tag " + " ".join(a for a in sys.argv[1:] if not a.startswith("/")) + " :: " + body + "\n")
rc = int(os.environ.get("FAKE_TAG_RC", "0"))
if rc:
    sys.stderr.write("aos-tag.sh: the round-trip did not match\n"); sys.exit(rc)
print("555")
'''

FAKE_VERIFY = r'''#!/usr/bin/env bash
printf 'verify %s %s\n' "$1" "$2" >> "$FAKE_LOG"
cat "$FAKE_VERIFY_OUT"
exit "${FAKE_VERIFY_RC:-0}"
'''

FAKE_SCOPE = r'''#!/usr/bin/env bash
printf 'scope %s\n' "$*" >> "$FAKE_LOG"
printf '%s\n' "$FAKE_SCOPE_OUT"
exit "${FAKE_SCOPE_RC:-0}"
'''

FAKE_T3 = r'''#!/usr/bin/env bash
printf 't3 %s\n' "$*" >> "$FAKE_LOG"
printf '%s\n' "$FAKE_T3_OUT"
exit "${FAKE_T3_RC:-0}"
'''

FAKE_BOARD = r'''#!/usr/bin/env bash
# A heartbeat (#47) is no turn read: its own log, never counted, always 0.
# FAKE_BEAT_SLEEP slows a beat that is not the done mark, so a test can catch one in flight.
if [ "$1 $2" = "merge-turn beat" ]; then
  case " $* " in *" --done "*) ;; *) [ -z "${FAKE_BEAT_SLEEP:-}" ] || sleep "$FAKE_BEAT_SLEEP" ;; esac
  printf '%s\n' "$*" >> "$FAKE_LOG.beats"; exit 0
fi
printf 'board %s\n' "$*" >> "$FAKE_LOG"
# Step 5b's mark read (#61): its own answer, never counted, so the turn answers keep their order.
if [ "$1 $2" = "main-red show" ]; then
  printf '%s\n' "${FAKE_RED_OUT:-MAIN-RED|clear}"; exit "${FAKE_RED_RC:-0}"
fi
# FAKE_BOARD_LATE_OUT answers every call after the first (the re-read before the merge).
n="$(cat "$FAKE_LOG.board-n" 2>/dev/null || echo 0)"; echo $((n + 1)) > "$FAKE_LOG.board-n"
if [ "$n" -ge 1 ] && [ -n "${FAKE_BOARD_LATE_OUT+x}" ]; then
  printf '%s\n' "$FAKE_BOARD_LATE_OUT"; exit "${FAKE_BOARD_LATE_RC:-0}"
fi
printf '%s\n' "$FAKE_BOARD_OUT"
exit "${FAKE_BOARD_RC:-0}"
'''

VERIFY_OK = ("OK    main is an ancestor of head  this head contains origin/main\n"
             "RESULT: OK — PR #7 head bbbbbbbb is the commit the evidence describes.\n")
VERIFY_DISJOINT = ("OK    main moved under head, disjoint  origin/main gained 3 file(s)\n"
                   "RESULT: OK — PR #7 head bbbbbbbb is the commit the evidence describes.\n")
VERIFY_FAILED = ("FAIL  PR head != remote head  forge says x, ls-remote says y\n"
                 "RESULT: FAILED — 1 check(s) say the evidence and the PR head disagree\n")


def _status(ready="yes", head=H0, signoff_head=H0, ci="ABSENT", notes="none", jobs="1", rc=0,
            checks="x"):
    return {"ready": ready, "head": head, "signoff_head": signoff_head, "ci": ci,
            "notes": notes, "jobs": jobs, "rc": rc, "checks": checks}


@pytest.fixture(autouse=True)
def _handoff_is_never_the_live_one(tmp_path, monkeypatch):
    # Every arm builds its env from `os.environ`, and an unset PR_MERGE_HANDOFF
    # makes the script resolve the LIVE fleet workspace from whatever cwd the
    # suite inherits. A tmp default means no arm can reach it by omission.
    monkeypatch.setenv("PR_MERGE_HANDOFF", str(tmp_path / "stray-handoff.md"))


@pytest.fixture
def land(tmp_path):
    bindir = tmp_path / "bin"
    bindir.mkdir()
    for name, body in (("gh", FAKE_GH), ("status", FAKE_STATUS), ("tag", FAKE_TAG),
                       ("verify", FAKE_VERIFY), ("scope", FAKE_SCOPE), ("t3", FAKE_T3),
                       ("board", FAKE_BOARD)):
        (bindir / name).write_text(body)
        (bindir / name).chmod(0o755)
    log = tmp_path / "calls.log"
    handoff = tmp_path / "handoff.md"

    def run(*flags, status=None, update=None, head=H0, parents=None, compare="ahead",
            verify_out=VERIFY_OK, verify_rc=0, merge_rc=0, after=None, issues=None,
            head_wait="2", moves_before_merge=None, tag_rc=0, script=None,
            handoff_env=True, cwd=None, verify_cmd=None, runs=None,
            push_run_wait="2", scope_out="RESULT: AUTHOR f.py", scope_rc=0,
            failed_steps=None, red_run="123", base=None, pr_base="main",
            unfinished=None, log_failed="", t3=None, as_is=False, mergeable=None,
            files=None, main_delta=None, board=(0, "MERGE-TURN|free"), board_late=None, arrived=None, red=None,
            body="Closes #41", links=None, links_after_resave=None, default_branch="main"):
        # The suites written before the as-is default drive the bring-forward
        # path, so the flag is on unless a test asks for the default (as_is).
        state = {
            "head": head,
            "failed_steps": failed_steps or [],
            "unfinished": unfinished if unfinished is not None else [0],
            "log_failed": log_failed,
            "red_run": red_run,
            "update": update if update is not None else [{"rc": 0, "out": "✓ PR branch updated", "moves": H1}],
            "parents": parents if parents is not None else {H1: [H0, MAIN]},
            "compare": compare,
            "merge_rc": merge_rc,
            "moves_before_merge": moves_before_merge,
            "after": after if after is not None else {
                "state": "MERGED", "mergeCommit": {"oid": "d" * 40},
                "closingIssuesReferences": [{"number": 41}]},
            "issues": issues if issues is not None else {"41": "CLOSED"},
            "runs": runs if runs is not None else [1],
            "labeled": False,
            "pr_base": pr_base,
            "mergeable": mergeable if mergeable is not None else ["MERGEABLE"],
            "files": files or [],
            "main_delta": main_delta or [],
            "arrived": arrived if arrived is not None else [0],
            "body": body,
            "links": links if links is not None else [[41]],
            "links_after_resave": links_after_resave,
            "default_branch": default_branch,
        }
        state_path = tmp_path / "gh-state.json"
        state_path.write_text(json.dumps(state))
        status_path = tmp_path / "status.json"
        status_path.write_text(json.dumps(status if status is not None else
                                          [_status(), _status(head=H1, ci="SUCCESS")]))
        for stale in (tmp_path / "status.json.n",):
            if stale.exists():
                stale.unlink()
        log.write_text("")
        (tmp_path / "calls.log.board-n").unlink(missing_ok=True)
        (tmp_path / "calls.log.beats").unlink(missing_ok=True)
        verify_file = tmp_path / "verify.txt"
        verify_file.write_text(verify_out)
        env = dict(os.environ,
                   PATH=f"{bindir}{os.pathsep}{os.environ['PATH']}",
                   AOS_AGENT="m-1[pr-merger|test:x]@h", AOS_SKILL="pr-merger",
                   FAKE_GH_STATE=str(state_path), FAKE_LOG=str(log),
                   FAKE_STATUS=str(status_path), FAKE_VERIFY_OUT=str(verify_file),
                   FAKE_VERIFY_RC=str(verify_rc),
                   PR_MERGE_STATUS=str(bindir / "status"), PR_MERGE_TAG=str(bindir / "tag"),
                   PR_MERGE_VERIFY=verify_cmd or str(bindir / "verify"),
                   FAKE_TAG_RC=str(tag_rc),
                   PR_MERGE_SCOPE=str(bindir / "scope"),
                   # board=(rc, out): the merge-turn renew (--lane) or show (no --lane); one answer for both.
                   PR_MERGE_BOARD=str(bindir / "board"),
                   FAKE_BOARD_RC=str(board[0]), FAKE_BOARD_OUT=board[1],
                   FAKE_SCOPE_OUT=scope_out, FAKE_SCOPE_RC=str(scope_rc),
                   PR_MERGE_POLL="1", PR_MERGE_HEAD_WAIT=head_wait,
                   PR_MERGE_MERGEABLE_WAIT="2",
                   PR_MERGE_ISSUE_WAIT="0",
                   PR_MERGE_PUSH_RUN_WAIT=push_run_wait,
                   PR_MERGE_LABEL_OFF_WAIT="2",
                   PR_MERGE_ABSENT_WAIT="1", PR_MERGE_CI_TIMEOUT="6",
                   PR_MERGE_LABEL_EVENT_WAIT="1", CLOSING_LINKS_WAIT="0",
                   PR_MERGE_POLL_SLEEP="0.05", PR_MERGE_SETTLE="0.05")
        # board_late=(rc, out): board.py's answer from its second call on (step 5b's re-read).
        env.pop("FAKE_BOARD_LATE_OUT", None)
        if board_late is not None:
            env.update(FAKE_BOARD_LATE_RC=str(board_late[0]), FAKE_BOARD_LATE_OUT=board_late[1])
        # red=(rc, out): `board.py main-red show` at step 5b (#61); None reads MAIN-RED|clear.
        env.pop("FAKE_RED_OUT", None)
        if red is not None:
            env.update(FAKE_RED_RC=str(red[0]), FAKE_RED_OUT=red[1])
        # t3=(rc, out) runs under T3 with a fake guard; None runs outside T3.
        env.pop("T3CODE_THREAD_ID", None)
        if t3 is not None:
            env.update(T3CODE_THREAD_ID="t-main", PR_MERGE_T3=str(bindir / "t3"),
                       FAKE_T3_RC=str(t3[0]), FAKE_T3_OUT=t3[1])
        if handoff_env:
            env["PR_MERGE_HANDOFF"] = str(handoff)
        else:
            env.pop("PR_MERGE_HANDOFF", None)
        if base is not None:
            env["BASE"] = base
        else:
            env.pop("BASE", None)
        if not as_is:
            flags = ("--bring-forward", *flags)
        proc = subprocess.run([str(script or SCRIPT), "7", *flags],
                              capture_output=True, text=True, env=env, cwd=cwd)
        calls = log.read_text().splitlines()
        return proc, proc.stdout + proc.stderr, calls, handoff

    return run


def _result(out):
    lines = [ln for ln in out.splitlines() if ln.startswith("RESULT:")]
    assert lines, out
    return lines[-1]
