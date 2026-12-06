# Seats, designs, the state file, the watch

Contents: The state file · The watch · The dead-man's switch · A fresh session · Launch templates · Dead
seats · Designs.

## The state file

`director.md`, in the directory `aos-workspace.sh fleet` prints. Rewrite the State block on every wake; only
append to the Log.

```md
## State
signature: <your signature>
thread: <$T3CODE_THREAD_ID>
session: <$CLAUDE_CODE_SESSION_ID>
project: <the T3 projectId of your thread>
switch: <scheduledTaskId of the dead-man's switch>
board: #<n>
settled-seen: <ISO time>
owner-seen: <position of the newest owner message you acted on>
settled-checked: <ISO time of the last settled-threads answer you acted on>
paused: no
titled: <yes once your own thread's title was regenerated (Setup, step 5)>
wakes: <wakes in this session>
readers: <the profiles: readers.md, "The profiles">
kept: <profile> <agentId> <ISO time of last use> <uses>; ...
designers: #<issue> <task id> <thread id> <ISO time> <drafting|council|folding>; ...
launched: <title> <thread id> <ISO time> [regen] [done]; ...
woken: <lane or #pr> <ISO time>; ...
adopted: #<pr> <thread id> <ISO time>; ...
orphans-reported: #<pr>; ...

## Log
<ISO time> <what you did, and why>
```

At rotation, move the Log to `director-<old board>.md` and keep the State block.

## The watch

`board.py watch` exits when something you act on changes, and beats the board for you. Its lines:
`../pr-protocol/scripts/board_watch.py` header. Arm it in the background, `timeout` 3300000 ms:

```sh
S=.agents/skills/pr-protocol/scripts
AOS_AGENT='<signature>' AOS_SKILL=pr-director $S/board.py watch --max-m 45
```

- One watch at a time: a second exits `WATCH-BUSY`. At Resume, arm with `--takeover`.
- To stop it: `TaskStop` on its task, or `board.py watch --takeover` then `TaskStop`.
- It never acks.

## The dead-man's switch

One T3 scheduled task checks that the watch still runs:

1. Call `list_scheduled_tasks`. Disable each `Board tick` task bound to this thread: `schedule_task` with its
   `scheduledTaskId` and `enabled: false`.
2. A `Director switch` task bound to this thread exists: write its id as `switch:`. One bound to another
   thread: disable it.
3. None: call `schedule_task` with `schedule: {type: "interval", everyMs: 3000000}`,
   `bindToCurrentThread: true`, `freshSession: false`, title `Director switch`, prompt `Use the pr-director
   skill. Dead-man's switch: check the watch (wake.md).` Write the returned id as `switch:`.

To disable it, pass `scheduledTaskId` from `switch:` with `enabled: false`; a call with no id creates a new
task.

## A fresh session

At a rotation, start a new session in your own thread. Between rotations, compact instead (SKILL.md,
"Context"). First wait for each running reader or council subagent to answer, and act on its answer (SKILL.md,
"Context").

1. Write the state file and the Log, with `wakes: 0`.
2. Run `../pr-protocol/scripts/aos-prune.py` and put its `PRUNE|summary` line in the Log. Exit 2: put the
   `PRUNE-ERROR` line there and go on.
3. Write your session report (pr-session-report, with `references/session-report.md`).
4. Call `schedule_task` with `schedule: {type: "once", runAt: <now + 2 minutes>}`,
   `bindToCurrentThread: true`, `freshSession: true`, title `Director resume`, prompt
   `Use the pr-director skill. Resume.`
5. End the wake.

## Launch templates

Launch every thread seat with `t3_thread_launch`: `modelSelection` with both `model` (yours unless the Plan names
another) and `instanceId` (e.g. `claudeAgent`); a `clientRequestId`; model and effort in the message too;
`workspaceStrategy` unset. Record it under `launched:`.

Take each title from `board.py title` (`TITLE|mode=<m>|<title>`: everything after the second `|`). With
`mode=generate`, add `regen` to the entry; once that seat has answered, `t3_thread_update` with
`action: regenerate_title` and its `threadId`, then drop `regen`.

- **Coordinator**, title from `board.py title coordinator --lane <x>`:

  > Use the pr-coordinator skill in board mode. Lane: <x>. Board: #<b>.
  > Director thread: <your thread id>. Model: <model>, effort <effort>.
  > Budget: one review owner per PR flagged REVIEW (pr-coordinator Setup step 4). Standing orders: <the lane's
  > adopted PRs, holds and ordering directives from the state file and the
  > Plan, or none>.

  A new seat reads no directive older than its start, so standing orders go in this message.

- **Adopter**, title from `board.py title adopter --pr <p>`:

  > Use the pr-coordinator skill in board mode as an adopter. Lane: <x>.
  > Board: #<b>. Director thread: <your thread id>. Model: <model>,
  > effort <effort>. Adopt PR #<p>: it has shown <FLAG> for <m> minutes.
  > Do not register, and take no queue work. Post your `lane-report`,
  > and write your session report, before you dispatch the merger: the
  > merge can settle your thread.

## Dead seats

Dead = `t3_thread_list` shows `settled`, `failed` or `cancelled` (a missing id may be in another project:
pass `projectId`). Clear it: `aos-tag.sh <board> stand-down --lane <x> --body-file <f>` under your own
signature, naming the dead thread.

## Designs

A designer is your child seat (pr-protocol `references/harness.md`, "Seats and reads"): no launch template, no
`launched:` entry, no settle. The budget counts each `designers:` entry. Each answer arrives as a wake. It posts
`design-done` on the board and also returns it: act on the first, and ignore the second.

1. **Launch.** Under T3: `delegate_task`, `mode: async`, `role: design`, `isolation: worktree`, Opus at effort
   `medium` in `target`, `title` from `board.py title designer --issue <n>` (everything after the second `|`).
   Elsewhere: the harness's agent tool, in the background. Brief: "Use the pr-designer
   skill on issue #<n> as the director's child seat. Board: #<b>. Model: opus, effort medium. Return the draft
   and stop." Record its task id and thread id under `designers:` as `drafting`.
2. **Council or not.** On the draft, decide the council and its size:
   - None: a small change, or one the record already settled. Review the draft yourself.
   - One member: one contract or gate.
   - Three members: a new surface, a contract change, a security gate, or a spec PR.
3. **Council.** Send the draft to read-only `Plan` subagents, all in one message, in the foreground, each on a
   different model the harness offers, effort `high` or lower (never `xhigh`). Same brief for each: the
   draft; the gates and contracts it crosses; "grep each new name across the source and the contracts for
   meanings it already has"; and "accept, change, or reject the recommendation, and why? Could any name or
   shape change meaning later?". Record `council`. One member: its answer is the review. Three: two that agree
   are the decision. No majority: send the designer back to revise once, and rerun. Still none: **For the
   owner**.
4. **Fold in.** Send the votes (or your review) to the designer: "Fold these in, post the decision, and post
   `design-done`." Under T3: `t3_thread_send` to its thread, `mode: auto`. Elsewhere: the harness's message
   tool. Record `folding`, and the new task id when the send returns one (a send to a finished child does).
5. **Review the record.** On `design-done`, give the record to a `check` reader, or read it yourself when
   short (never a code diff). It must name the problem, the decision, the rejected options, and the review
   (the council's vote, `reviewed by director`, or "settled by <source>"). Then:
   - **Accept, spec PR:** remove `design-wanted` from the issue. Label the spec PR `lane:<x>`, and post a
     `directive`: "land spec PR #<m>: mark it ready, one docs round." Schedule the build issues when it merges.
   - **Accept, decision comment:** remove `design-wanted`, then schedule.
   - **Send back:** send the designer what is missing, as in step 4.

   On accept, drop its `designers:` entry. A dead designer ("Dead seats"): drop the entry and launch a new one
   with the record so far.

Settling seats (`t3_thread_organize`, `action: settle`, its `threadId`):

- When an adopter's PR merges, mark it `done`, and settle once its session report is written:
  `aos-reports.py has --thread <id>`. Exit 1, and `aos-reports.py required --role pr-coordinator` says
  `yes`: wake the seat to write it, and settle on a later wake.
- A coordinator stays up while its lane has work; the stop rule clears it.
- A settle the T3 settings refuse: leave the thread, note it in the Log.
