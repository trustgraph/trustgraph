# The wake

Contents: The loop · What woke you · The sweep table · Settled threads · Seats and designs · The stop rule.

## The loop

Every wake: at most one sweep and one round of acts, never a foreground wait.

1. Read what "What woke you" (below) names. Most wakes then run `board.py sweep`. Add one to `wakes:`.
   `settled-checked:` 45+ minutes old: also ask a `summary` reader for Settled threads.
2. Read the sweep's BOARD line:
   - A newer claim than yours, from a thread that is not `$T3CODE_THREAD_ID`: post `stand-down`, stop the
     watch, disable the dead-man's switch, tell the owner, stop.
   - No claim from you on the board: post your `director-claim`.
   - `rotate=due`: do steps 3 to 5 on this board first, then queue hygiene (SKILL.md, "Scheduling", step 7).
     Then run `board.py open`, post your claim on the new board, set `board:`, and move the Log
     (`references/seats.md`). Wake each lane: "Board rotated to #<new>." Start a fresh session (SKILL.md, "Context").
   - `open_boards=` lists more than one board: `board.py close <n>` each one that is not current.
3. Act on each sweep line (The sweep table). Exit 2: act on the lines that printed only.
4. Seats and designs (below). Regenerate the title of each `regen` seat that has answered once
   (`references/seats.md`, "Launch templates").
5. Update the Plan if anything moved. Rewrite the state block and append to the log as you act, not at the
   end.
6. Run `board.py ack <id>` with the sweep's `MARK` id, if any.
7. Unless this wake stopped you, paused you or ended the goal, run `board.py watch --rebase`
   (`references/seats.md`, "The watch"). `WATCH-REBASED`: done. `WATCH-NONE`: arm it.
8. Write to the owner only as SKILL.md, "Then stop", says.

## What woke you

Key on the watch's exit code and its last `WATCH-` header line. A `WATCH-ERROR` above a `WATCH-CHANGE` is a read
that failed once, then held. `WATCH-ERROR|board-sync` (the project board's sync, `AOS_PROJECT`) never wakes you; seen at
two wakes in a row, put it under **For the owner**.

| wake | read | then |
| :--- | :--- | :--- |
| `WATCH-CHANGE` | its lines: `EVENT` acts, `+` new lines, `-` lines gone | the loop |
| `WATCH-HEARTBEAT` | nothing | `board.py heartbeat`, then the loop |
| `WATCH-ERROR`, exit 3 | its lines | `board.py sweep` once. Fails too: **For the owner**, re-arm. Two such wakes in a row: tell the owner |
| `WATCH-CLAIM` | the thread it names | as for a newer claim (the loop, step 2) |
| `WATCH-BUSY`, exit 4 | its `session=` | yours: nothing. Not yours: arm with `--takeover` |
| `WATCH-STOPPED` | nothing | `paused: yes`: nothing. Else `board.py watch --status`: `WATCH-NONE`, arm it; `WATCH-RUNNING`, nothing. Another session's takeover is taken back only by the dead-man's switch |
| a seat's message | the message | act on it (`design-done`: Designs, `references/seats.md`), then the loop |
| a kept reader's answer, or a designer's answer | the answer | act on it (designer: Designs, `references/seats.md`), then the loop |
| the dead-man's switch | nothing | `paused: yes`: end. Else `board.py watch --status`: `WATCH-NONE`, arm it, then the loop; `WATCH-RUNNING` with your `session=`, end silently; another session's, arm with `--takeover`, then the loop |
| the owner | the message | SKILL.md, "Owner message" |

**A rule with a time in it** (a STALL wake 20 minutes ago): arm with `--max-m` = the smaller of 45 and the
fewest minutes left on any such rule (`--takeover` to change it). The watch wakes on a line change, not on
a line that stays.

**A seat's liveness** without a fresh reader answer: `t3_thread_read` on its thread, `limit: 1`,
`maxCharsPerItem: 200`; read `status` and `settled`.

## The sweep table

| line | action |
| :--- | :--- |
| `EVENT register`, `EVENT directive` | none |
| `EVENT lane-report` | triage each new `followups:` issue, then group and queue them as batches (SKILL.md, "Scheduling", step 4). A decision the lane needs: a `directive` (yours, or the owner's answer via **For the owner**) |
| `EVENT lane-report` naming a red gate, or a red CI run on main | `board.py main-red set --note "<run or gate commit>" [--issue <n>]` (`--issue`: the issue that tracks the red; a land run of a PR that closes it goes on as the fix, #61) (`../pr-protocol/references/active-board.md`, "Main is red"). Only you set and clear it. Then as for `MAIN-RED\|set` |
| `EVENT design-done` | review the design (Designs, `references/seats.md`) |
| `EVENT stand-down` | none; the next sweep shows the lane |
| `NEW` | triage now (`docs/agents/issue-tracker.md`), then schedule or leave it. Owner keeps it off the board: `board.py offboard <n>` |
| `UNLANED` | add the `lane:<x>` label of its area |
| `LANE … IDLE` | schedule work for the lane, if any serves the goal |
| `LANE … WAITING` | thread settled, failed or cancelled: post `stand-down --lane <x>`, launch a new coordinator. Idle and no wake in `woken:` in the last hour: wake it. Running: none |
| `LANE … UNSEATED` | launch a coordinator (`references/seats.md`, "Launch templates") |
| `LANE … BUSY` | none, unless its thread is dead: as for WAITING |
| `QUEUE-LOW` | queue the lane's next items (SKILL.md, "Scheduling", step 5), if any serves the goal |
| `FLAG … SPLIT-ASK` | none: the coordinator rules. A ruling that files or frees an issue: triage and schedule it |
| `STALL … SPLIT-ASK` | as for other `STALL`. Only a tagged ruling clears it: ask the lane to post it tagged |
| `FLAG` | none |
| `FLAG … REVIEW … stack_top=<p>` | none; act on the top PR `#<p>`'s own `REVIEW` line |
| `STALL … NOSTART` | wake the lane once, naming the PR. Still stalled 15+ minutes after: **For the owner** |
| `STALL … REVIEW … lane_busy=yes` | none. At 90 minutes, wake the lane, at most once an hour |
| `STALL … REVIEW … lane_busy=no` | not in `woken:`: wake the lane naming the PR and its age, record `#<p>`, `--max-m 20`. Woken 20+ minutes ago: launch an adopter and `directive` the lane: "PR #<p> is adopted; drop it, and unlink it from your thread." Adopter live 40+ more minutes: **For the owner**. Adopter dead: launch another |
| other `STALL` | wake the lane once, arm with `--max-m 15`. Still stalled 15+ minutes after: **For the owner**. Never adopt a PR that is merging |
| `MERGE-TURN\|held` | none, unless `stale=yes` or its `thread=` is dead: `board.py merge-turn release --force`, and wake the lanes waiting for it. A `MERGE-TURN\|land-live` refusal (exit 1, #58): the lane's land run is still beating. Wait for it to end; at `stale=yes`, `--force` releases it |
| `STALL\|merge-turn\|LAND-…` | the lane holds the turn and no land runs (#47): `NONE` (no run since the take), `DONE` (the last run ended, no release), `DEAD` (the run died). Wake the lane once. Its thread is dead, or still stalled 15+ minutes after: `board.py merge-turn release --force`, and wake the lanes in `MERGE-QUEUE` |
| `MERGE-QUEUE` order is wrong for the goal (an urgent batch waits behind others) | `board.py merge-turn yield --lane <x> --to <y>` puts lane x just after lane y (#48). Wake both lanes. Never edit the queue file by hand |
| `MAIN-RED\|set` | main's newest CI run on the base is green: `board.py main-red clear`, and wake the lanes in `MERGE-QUEUE`. Still red: a lane must hold the fix (a `p0=main-red-fix` queue line, or the turn). None does: `directive` the lane that owns the red to take the turn with `--main-red-fix` |
| `COLLIDE` | one `directive` per lane (`--lane <x>`): the PR with more files merges first, the other waits. Or add `held`, with its release under **Holds** |
| `ORPHAN … age_m≥30` | label it `lane:<x>` for its area and launch an adopter. Owner keeps it off: `board.py offboard <p>`. Otherwise **For the owner** once, recorded in the state file |
| `INSTRUMENT` | run the sweep again once. Still failing: tell the owner |

"Wake" = `t3_thread_send` to the lane's `thread=` with `mode: auto`, never `mode: queue`. Name the board and
what changed. Post the act it announces on the board too, and follow every `directive` with a wake of its lane.

Post a directive with `aos-tag.sh <board> directive --lane <x> --body-file <f>`, or `--lane all`.

## Settled threads

On a `WATCH-HEARTBEAT` wake and at Resume, brief a `summary` reader (`references/readers.md`) with `settled-seen:`, your
own thread id, and this list:

1. `t3_thread_list` with `settled: true`, limit 50, three pages (`cursor`); it is not in `settledAt` order
   and covers this project only. Filter each saved page file, never read it whole:
   `jq -r '.threads[] | select(.parentThreadId == null and .settledAt >
   "<settled-seen>") | "\(.settledAt) \(.threadId) \(.itemCount) \(.title)"'`.
   Skip the director's own thread.
2. Per thread: `t3_thread_read`, `afterPosition: max(0, itemCount - 8)`, limit 8, `maxCharsPerItem` 8000.
   Read the last `assistant_message` (if `textTruncated`, again with its `itemId` and `nextTextOffset`).
3. Answer one line per thread: `<threadId> <settledAt> done` or
   `<threadId> <settledAt> followups: <one line each>`, or `question: <the priority or scheduling question>`.
   Then the newest `settledAt` read.
4. Liveness: the status of each `thread=` you name (live `launched:` seats and LANE lines).

On the answer:

- Follow-ups: find or file each issue (`docs/agents/issue-tracker.md`), and triage it. Then group and queue
  them as batches (SKILL.md, "Scheduling", step 4). Post them once:
  `lane-report --lane director`, with the thread's link and a last line `followups: #n, #m`.
- A question: answer in a `directive`, or under **For the owner**.
- Dead seats: `references/seats.md`, "Dead seats".
- Then set `settled-seen:` to the newest `settledAt` read, and `settled-checked:` to now. An answer you have
  not acted on leaves both unchanged.

## Seats and designs

A seat is live when its `launched:` entry is not `done` and its thread is not dead. Live seats and
`designers:` entries count against the budget. Seat each `UNSEATED` lane. Budget room left: launch a
designer for the best `DESIGN` line from `board.py candidates` with `taken_by=none` and no
`designers:` entry for it (`references/seats.md`, "Designs").

## The stop rule

When nothing is queued, no lane PR is open, `designers:` is empty, no adopter seat in `launched:` is live,
and no candidate serves the goal:

1. Post a `directive --lane all` to stand down, and wake each lane.
2. On later wakes, clear each dead seat (`stand-down --lane <x>`).
3. When every LANE line shows `coordinator=none`: write your session report (pr-session-report, with
   `references/session-report.md`), run `board.py close`, stop the watch, disable the dead-man's switch, and
   tell the owner the goal is met.

You stay the repo's director: the owner's next message starts the next goal.
