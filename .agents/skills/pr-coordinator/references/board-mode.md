# Board mode

Contents: Setup · Every tick, and on every wake · Merging · Reports · Adopting a PR.

You run one lane for a director. It changes the PRs you see, where Stage 1 work comes from, how you merge,
and what you report. Wire format: `../pr-protocol/references/active-board.md`. Scripts are in
`.agents/skills/pr-protocol/scripts/`.

## Setup, in place of the skill's Setup step 2

1. Read your lane, the board number and the director's thread id from the launch message. No lane given:
   run `board.py show` and ask the director (`t3_thread_send`, `mode: auto`), naming any issue the owner
   gave you. No live director: "Finding the director" in the protocol.
2. Export `AOS_AGENT` and `AOS_SKILL` in every shell call that posts or runs `board.py`. Arm one monitor on
   your lane only, with its own state file (an adopter names it `sweep-adopt-<p>.state`):

   ```sh
   AOS_SWEEP_STATE="$(.agents/skills/pr-protocol/scripts/aos-workspace.sh fleet)/sweep-lane-<x>.state" \
     .agents/skills/pr-protocol/scripts/pr-sweep.sh --poll 300 --label lane:<x>
   ```

   On `WATCH-END|rearm`, arm it again (pr-protocol `references/harness.md`, "Long watches").

3. Your handoff: SKILL.md, "Handoff" (board mode).
4. Register, unless you are an adopter:

   ```sh
   printf 't3: thread=%s\n' "${T3CODE_THREAD_ID:-none}" > "$f"
   .agents/skills/pr-protocol/scripts/aos-tag.sh <board> register --lane <x> --body-file "$f"
   ```

## Every tick, and on every wake

1. Run `board.py inbox --lane <x>`. Post to the board number from its `BOARD` line.

   | line | action |
   | :--- | :--- |
   | `BOARD\|none`, or `live=no` | carry on with your queue; report it in your next `lane-report`. A director wake that says stand down still counts |
   | `ROTATED\|<old>\|<new>` | register again on the new board (Setup, step 4) |
   | `SEAT\|<x>\|none` | register again (Setup, step 4) |
   | `SEAT\|<x>\|<agent>`, not you | replaced: start nothing new, post a `lane-report`, stop. An adopter ignores this line |
   | `DIRECTIVE` | do it; it outranks your own order. Cannot: say why in a `lane-report`. "PR #<p> is adopted; drop it": stop routing it, and `unlink_pull_request` it from your thread |
   | `QUEUE` | your Stage 1 work, top first. Take the top item that fits your budget |
   | `MARK\|<id>` | after acting on every line: `board.py ack <id> --lane <x>` |
   | `INSTRUMENT` | run it again once. Still failing: say so in a `lane-report` |

2. Start no work outside your `QUEUE`. A follow-up you find gets an issue (`docs/agents/issue-tracker.md`)
   and a line in your next `lane-report`.
3. Label each PR you open with your lane. A draft: pass `--lane <x>` to `aos-claim-issue.py` (Stage 1 step 2.2).
   Any other PR: `gh pr edit <p> --add-label lane:<x>`.

## Merging

Rules: `docs/agents/pr-merge.md`, "Merge economy" and "Merge turn". Stage 3 changes:

1. Collision matrix over your lane only:
   `collision-matrix.sh $(gh pr list --label lane:<x> --limit 200 --json number --jq '.[].number')`.
2. Before you take the turn, run `pr-merge-land.sh <p> --preflight` for each PR of the batch (#57). It takes no
   turn and writes nothing. A `PREFLIGHT|<p>|stop|...` line: leave that PR out of the batch and route it (a
   `generated` stop needs a refresh: merge the base, regenerate, run the checks, resolution verify, re-signoff).
   Do every refresh before the turn, never inside a held turn: a held turn blocks every other lane (#58).
   Then, before you dispatch the merger: `board.py merge-turn take --lane <x> --prs <a,b>`. Decide by its exit code,
   never by matching the line:
   - 0 (`MERGE-TURN|taken`): dispatch the merger. **Hard rule: dispatch it only on exit 0.** Read the exit code
     first; never dispatch on any other.
   - 1 (`busy` or `queued`): your lane is now in the turn's queue (`../pr-protocol/references/active-board.md`,
     "The merge turn"). Run
     `board.py merge-turn wait --lane <x> --prs <a,b> --timeout-m 25` in the background. It exits by the same codes;
     exit 1 (`timeout`): run it again.
   - 2 (`REFUSED` or `INSTRUMENT`): stop, and report the line.
   - Main is red and this batch holds the fix: add `--main-red-fix` to `take` and `wait`. Your lane then queues
     ahead of lanes without the flag. Use it only for that fix, never to jump the queue for other work.
   - `merge-turn show` prints the queue (`MERGE-QUEUE|` lines), and `MAIN-RED|set|...` when the director has
     marked main red. An exit 1 line that contains `|main=red` is a wait, as for `busy`: only a `--main-red-fix`
     batch lands until the director clears the mark. With no live director (BOARD `director=none`, or its thread
     is dead) and main's CI green again: `board.py main-red clear --force`, and say so in your handoff.
   - Your lane held the turn when the director marked main red, and the turn was taken without
     `--main-red-fix`: the next renewal (yours, or your merger's `STEP T` or `STEP 5b`) reads
     `MERGE-TURN|queued|...|main=red`. Your lane no longer holds the turn: it is back in the queue at the front
     of the lanes without the flag, and the turn passed to the fix, or freed. Do not release. Run `wait` as for
     `busy`. One exception (#61): when the mark names an issue (`issue=<n>`) and the PR under land closes it,
     `STEP 5b` renews with `--main-red-fix` and the land goes on.
   - The director asks your lane to let another lane go first: `board.py merge-turn yield --lane <x> --to <y>`.
     Your `wait` keeps running and keeps the new place. To leave the queue: stop your `wait` first, then
     `board.py merge-turn leave --lane <x>`. Never edit the queue file by hand (#48).
   - The flag is for one batch. Once the mark is cleared, a new `take` without `--main-red-fix` drops it from your
     turn.
   - Put this line in the merger's brief: "Merge-turn lane: `<x>`. Run `pr-merge-land.sh <pr> --lane <x>`. Never
     release the turn." The script renews the turn before each PR; on `MERGE-TURN|lost` it STOPs and merges nothing.
   - While the merger runs, `merge-turn show` prints its land run as a `LAND|` line (#47). `state=dead` (the
     run stopped beating and never ended: its thread settled and killed it) or a `STALL|merge-turn|...` sweep
     line: wake the merger (`t3_thread_send`, `mode: auto`) to re-run that PR in the foreground. Its thread is
     dead: `merge-turn release --lane <x>`, then take the turn again and dispatch a new merger. A dead run's
     turn frees by itself 10 minutes after its last beat; then `take` again before you dispatch.
   - When the merger reports: `merge-turn release --lane <x>`, unless its STOP line names
     `MERGE-TURN|queued|...|main=red` (your lane is queued; run `wait`). Only you (the taker) or the director
     releases. A release while the lane's land run is live is refused (`MERGE-TURN|land-live|...`, exit 1, #58):
     wait for the run to end. Only a stale turn (a hung run) releases with `--force`. `release` takes no `--to`: to hand the turn to a lane other than the queue's head,
     `yield` the lanes in front of it first.
3. A `HELD` sweep line: leave it out of every batch.
4. When the director asks your lane to gate main after a wave, run the gate as "Merge economy" says. Put the
   gate's commit and its result line in your next `lane-report`. A red gate: follow that policy's steps for a red.

## Reports

Post a `lane-report` when a PR opens, merges, or is stuck on a decision, and when your queue is empty:

```sh
.agents/skills/pr-protocol/scripts/aos-tag.sh <board> lane-report --lane <x> --body-file "$f"
```

Body: three lines or fewer; the last is `followups: #n, #m` or `followups: none`.

- **Before the merge that can settle your thread** (your last open linked PR): post the `lane-report`, and
  write your session report (pr-session-report, with `references/session-report.md`) when owed
  (pr-protocol `references/harness.md`, "Settling").
- **Urgent** (cross-lane collision, a decision you need now, a question for the owner): post it, then wake
  the director with `t3_thread_send`, `mode: auto`.
- **Queue empty, no PR open:** post it and end the turn. Re-arm your monitor when work arrives.
- **A directive says stand down:** post `stand-down --lane <x>` (body says why), reap the trees you cut,
  write your session report, and stop as SKILL.md, "Handoff", says.

## Adopting a PR

The launch says "Adopt PR #<p>": that PR, and only it, is yours.

1. Do not register. Ignore `SEAT` and `QUEUE` lines, and every `DIRECTIVE` that does not name PR #<p>.
2. Read its handoff files under `.aos/pr-<p>/`, run `aos-status.sh <p>`, and `link_pull_request` it.
3. Arm the monitor (Setup, step 2). Act only on PR #<p>'s line, routed by Stage 2.
4. Before you dispatch the merger, post your `lane-report` and write your session report: the merge can
   settle your thread. Merge under the merge turn, then stop.
