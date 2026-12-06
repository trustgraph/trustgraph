# Active board

Contents: Find it · The body · Comments · Labels · The merge turn ·
Rotation · Finding the director. Scripts are in `scripts/`.

The board is the director's channel to the lanes: one open issue labeled
`active-board`, a new one each day. A closed board's last comment is that
day's report.

**Find it** with `scripts/board.py show` (pointer `.aos/active-board` in
the primary checkout, else the open `active-board` issue). It prints:

```
BOARD|<n>|opened=<date>|rotate=due|no|director=<signature>|thread=<t3 thread id>|heartbeat_m=<m>|live=yes|no
```

`BOARD|none`: no board. `live=yes`: a director claim stands and its
heartbeat (body line 1) is ≤30 minutes old. `board.py watch` beats for the
director while it touched the board in the last hour.

**The body** is the director's: heartbeat line, then Plan (`board.py plan`,
`board.py heartbeat`). Others only read it.

**Comments** are tagged acts (`aos-tag.sh <board> <action>`):

| action | posted by | fields | means |
| :--- | :--- | :--- | :--- |
| `director-claim` | director | — | newest claim stands; an older claimant stands down. Body: `t3: thread=<id>` under T3 |
| `register` | coordinator | `lane` | runs the lane; newest per lane stands. Body: `t3: thread=<id>` under T3 |
| `directive` | director | `lane` (`all` = every lane) | start, drop, hold or merge, and why. Say what moved, not what remains |
| `lane-report` | coordinator | `lane` | what changed. Last line: `followups: #n, #m` or `followups: none` |
| `design-done` | designer | — | the issue, and the spec PR or decision comment id |
| `stand-down` | any seat | `lane` (optional) | nulls the same agent's claim or lane registration. The director's lane stand-down clears that lane's seat, whoever holds it |

`board.py sweep` (director) and `board.py inbox --lane <x>` (coordinator)
print acts newer than the seat's last `board.py ack`, ending `MARK|<id>`. Ack
that id as the tick's last step. The watch never acks.

**Labels:**

| label | written by | means |
| :--- | :--- | :--- |
| `ready` | director only | scheduled: the lane may start it |
| `lane:<x>` | director on issues and on PRs it hands to a lane; the coordinator on PRs it opens | which lane owns it |
| `active-board` | director | the open board: one issue each day |
| `design-wanted` | triage adds it; the director removes it when it accepts a design | needs a design before anyone builds it |
| `held` | director only | do not start or merge until the board says so. `pr-sweep.sh` shows a held READY PR as `HELD` |
| `off-board` | the director, for the owner (`board.py offboard <n>`) | the sweep skips it until the label is removed |

**The merge turn.** `board.py merge-turn`: one turn per machine. Take it, naming the batch's PRs, before dispatching a
merger; release it when the merger reports. A `take` from the holder's lane renews it (any signature: the merger renews
between PRs) and adds its `--prs`; a merger never releases it. The merger renews with `take --renew`, which never takes
a turn its lane lost (`MERGE-TURN|lost`). A `take` or `wait` from another lane joins a FIFO queue, once per lane; a
freed turn passes to the queue's head. A `take` or `wait` with `--main-red-fix` (the batch fixes a red main) joins
ahead of every request without the flag, and `show` marks it `|p0=main-red-fix`. It never takes a held turn. The turn frees itself 15 minutes (`AOS_MERGE_TURN_GRACE_M`) after the last named
PR merged or closed, when no renewal came in those 15 minutes either. A turn passed to the queue's head frees 10 minutes
(`AOS_MERGE_TURN_TAKE_M`) after the pass when the head never takes it. Older than 120 minutes is stale, and so is a
queued request; the director releases a dead holder's turn with `--force`. Short of the 120-minute stale limit, a turn whose land
run is live never frees, and a `release` under a live run is refused with
`MERGE-TURN|land-live|lane=<x>|pr=<p>|step=<s>|beat_m=<m>|retry when it ends` (exit 1, #58). A dead run frees the turn
by itself. A stale turn frees even under a live run (a hung run), and `--force` then releases it. `release` takes no `--to` (`REFUSED`, exit 2): reorder with `yield` first.

**The land heartbeat (#47).** `pr-merge-land.sh --lane <x>` beats the lane's land record
(`board.py merge-turn beat`) at each step and every 60 seconds (`PR_MERGE_BEAT_S`), and marks it done on exit.
`merge-turn show` prints `LAND|lane=<x>|pr=<p>|step=<s>|state=<live|dead|done>|beat_m=<m>[|rc=<n>]` after the other
lines. `dead` is a run with no beat for 3 minutes (`AOS_LAND_STALE_M`) and no done mark: the harness killed it (a
settled thread takes its background tasks). Such a turn frees 10 minutes (`AOS_LAND_DEAD_M`) after the last beat,
when no renewal came since; a merger still alive reads `MERGE-TURN|lost` at its next renewal and merges nothing. A
fresh take or pass drops the lane's old record. The sweep prints `STALL|merge-turn|LAND-<NONE|DONE|DEAD>|lane=<x>|
pr=<p>|step=<s>|idle_m=<m>` when the turn is held, no run is live, and nothing beat or renewed for 20 minutes
(`AOS_LAND_IDLE_M`).

**Reorder the queue (#48).** Never edit the queue file by hand. Both commands work under the board lock, print the
queue after, and never pass the turn:

- `board.py merge-turn yield --lane <x> --to <y>`: moves lane x to just after lane y. Use it when the director asks
  a lane to let a more urgent batch land first. The lane's running `wait` keeps its new place. A `--main-red-fix`
  request never goes behind one without the flag (exit 1, `refused`). Exit 0 `yielded`; exit 1 `holding`,
  `not-queued` or `refused`.
- `board.py merge-turn leave --lane <x>`: takes the lane out of the queue. Stop the lane's `wait` first: its next
  poll queues it again, at the back. Exit 0 `left`, or `not-queued` (nothing to do); exit 1 `holding`.
- A lane that holds the turn (or was passed it) gets `MERGE-TURN|holding|lane=<x>|release first` (exit 1). Release
  the turn instead: the release passes it to the queue's head.

**Main is red.** `board.py main-red set --note <why> [--issue <n>]|clear|show`: the director's mark that main is red (one owner, so
no two seats make conflicting calls). Set and clear need `AOS_SKILL=pr-director`. While it is set:

- A freed turn passes only to a `--main-red-fix` request. With none in the queue, the turn stays free.
- An unflagged `take` or `wait` reads `busy` or `queued` with `|main=red` (exit 1) and joins the queue.
- A renewal of a turn taken without the flag reads `MERGE-TURN|queued|head=<fix lane or none>|queued=<n>|main=red`
  (exit 1), so the merger stops before its next PR. The turn does not wait out its grace: the lane goes back into
  the queue at the front of the lanes without the flag, and the turn passes to a flagged head, or frees. A flagged turn keeps its flag while the mark is set; with no mark, the
  holder's own new `take` without the flag drops it (its merger's `--renew` keeps it).
- `pr-merge-land.sh` renews (or, with no `--lane`, reads the turn, the queue and the mark, #41) again just before its
  merge (`STEP 5b`). A mark set during a run's CI wait stops that run with nothing merged. The STOP line says the lane
  is queued again and waits for the fix lane.
- The named fix is the exception (#61). `--issue <n>` names the issue that tracks the red. A re-set adds it to a mark
  set without one. When the PR under land closes that issue (its closing links, read just before), `STEP 5b` renews
  with `--main-red-fix`, and the land goes on. With no `--lane`, the mark is then no STOP.
- `merge-turn show` and the sweep print `MAIN-RED|set|agent=<a>|age_m=<m>[|issue=<n>]|note=<why>`. A `pr-merge-land.sh`
  run with no `--lane` STOPs on that line.

`clear` takes the `--main-red-fix` flag off the held turn and every queued request (the flag lasts one red
episode; a `clear` with no mark set does this too), lets the queue run in its normal order, and passes a free turn to the queue's head at once. A lane that
holds the fix for a later mark takes the turn with the flag again. The mark never expires by itself; `age_m` shows how long it has
been set. **No live director** (the BOARD line says `director=none`, or the director's thread is dead): nobody sets
the mark, and the merge turn works as above without it. A mark the last director left behind is cleared by a
coordinator or the owner with `board.py main-red clear --force`, once main's CI is green. `--force` works only
with `clear`: the script never reads main's CI, so only the director sets the mark.

**Versions.** Every lane worktree must run pr-skills v0.1.10 or later before a director uses the mark. A v0.1.8 or
older `board.py` ignores the mark and drops the `--main-red-fix` flag on its renewals. A v0.1.9 `board.py` obeys the
mark but keeps a held turn through it, and its `pr-merge-land.sh` does not read the mark again before the merge.

An issue is taken when an open PR body links it (`references/tags.md`, "Issue claims").

**Rotation.** On `rotate=due` the director runs `board.py open` (new board,
Plan carried, report posted, old closed). `inbox` prints
`ROTATED|<old>|<new>`; the coordinator registers again (the roster falls back
to the old board's registrations until then).

## Finding the director

A coordinator or designer checks at setup, unless a director launched it.
Subagents never check. `pr-work-on-issue` runs steps 1 and 2 only.

1. Run `board.py show`.
2. `live=yes`: under T3, send urgent news to its `thread=` with
   `t3_thread_send`, `mode: auto`. Post it on the board too.
3. `live=no` or `BOARD|none`, under T3: ask the user once, "No live
   director on the active board. Start one?" On yes, `t3_thread_launch` a
   thread titled with the text after `TITLE|mode=<m>|` from
   `scripts/board.py title director`, message `Use the pr-director skill.`
   Never start one without asking.
4. `live=no`, no T3: say so in your report and continue.
