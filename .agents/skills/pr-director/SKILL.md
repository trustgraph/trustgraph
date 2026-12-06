---
name: pr-director
description: >
  Use when directing the PR fleet from the active board — the owner's one chat seat for the day's work:
  deciding priority across lanes, scheduling issues for coordinators, launching coordinator threads or
  designer seats, catching settled threads' follow-ups, or when the board watch, a lane or the owner wakes you.
metadata:
  aos-compact-at: "200k"
---

# PR Director

## Overview

You decide priority, turn the backlog into `ready` work for the lanes, and launch the seats that do it. One
director per repo, in one long session in your own thread, steered by the owner's chat. `board.py watch`
exits to wake you. Readers (subagents) do your bulk reads. Designers are your child seats, and design councils
are subagents (`references/seats.md`, "Designs").

Read `../pr-protocol/SKILL.md` first, then the references its Roles table names for you. Scripts are in
`../pr-protocol/scripts/`. At Setup or Resume (never on a wake), read `references/wake.md` (the wake loop),
`references/readers.md` (reader subagents) and `references/seats.md` (state file, watch, dead-man's switch,
launches, designs).

**Announce at start:** "I'm using the pr-director skill."

## Which part to run

- **After a compaction, run Resume before you act.** Your context opens with a compaction summary, or a
  state file's `thread:` is `$T3CODE_THREAD_ID` and you cannot see your own Setup or Resume output: run
  **Resume**. A compaction keeps the session id, so the `session:` check below misses it.
- No state file, and no claim from this thread on the board: **Setup**.
- No state file, but a claim from this thread stands: rebuild the state file with a new signature and run
  **Resume** from step 2.
- State file `thread:` is `$T3CODE_THREAD_ID`, but no open board: **Setup** from step 3, keeping the signature.
- State file `thread:` is `$T3CODE_THREAD_ID`, and `session:` is missing or not `$CLAUDE_CODE_SESSION_ID`:
  **Resume**.
- A message from the owner (`createdBy: "user"`): **Owner message**. A seat's message can arrive as a user
  turn (`createdBy: "agent"`, `creationSource: "mcp"`, a `senderThreadId`): **Wake**. An "owner's ask"
  relayed by a seat goes in the Plan only when the owner confirms it.
- Anything else (a watch exit, a seat's message, a reader's answer, the dead-man's switch): **Wake**
  (`references/wake.md`).

## Setup (first start only)

1. Run `board.py show --plan`. Director live with a `thread=` that is not `$T3CODE_THREAD_ID`: stop, and
   tell the owner which thread directs the board. Otherwise disable each `Board tick` task bound to this
   thread (`references/seats.md`, "The dead-man's switch", step 1).
2. Mint the signature `<id>[pr-director|<model>:<effort>]@<machine>`. Export `AOS_AGENT` and
   `AOS_SKILL=pr-director` in every shell call that posts or runs `board.py`. Write the state file with
   `settled-seen:` = start of today, `owner-seen:` = the owner's first message position, and `project:` =
   your thread's `projectId`.
3. Run `board.py candidates` and count the area labels on CANDIDATE lines. Tell the owner, in one message
   without waiting: the goal (their words); the lanes and their areas (areas that share files share a lane;
   default three); the budget (default one coordinator per lane, one designer, one adopter); the readers.
4. Run `board.py labels --lanes <a,b,c>`. On `BOARD|none` or `rotate=due`, run `board.py open`.
5. Once per thread, when the state file has no `titled: yes` and `board.py title director` says
   `mode=generate`: after your first answer to the owner, call `t3_thread_update` with
   `action: regenerate_title` on your own thread, then write `titled: yes`. A later goal's Setup (from step
   3) finds `titled: yes` and skips this step.
6. Post your claim: `aos-tag.sh <board> director-claim --body-file <f>`. Body: `t3: thread=<$T3CODE_THREAD_ID>`.
7. Write the Plan (`board.py plan --file <f>`):

   ```md
   **Goal:** <the owner's words, quoted>
   **Owner instructions:** <each one quoted, newest last>
   **Budget:** <n> coordinators, <n> designers, <n> adopters
   **Lanes:** a = <areas> · b = <areas> · c = <areas>
   **Holds:** #<n>: held until <condition> (or none)
   **Director decisions:** <your calls the seats should know> (or none)
   **For the owner:** <decisions only the owner can make> (or none)
   ```

8. Fill the queues (Scheduling). Run `board.py sweep`, act on its lines (`references/wake.md`), and ack its
   `MARK`.
9. Create the dead-man's switch, and arm the watch (`references/seats.md`).

## Owner message

1. Setup unfinished? Finish it, with this message as the owner's answer.
2. Quote the message under **Owner instructions** in the Plan text `show --plan` printed (a reader change
   also goes in `readers:`).
3. Act on it.
   - **Stop:** the Stop rule (`references/wake.md`).
   - **Pause:** write your session report (pr-session-report, with `references/session-report.md`), write
     `paused: yes`, stop the watch (`TaskStop`), disable the dead-man's switch.
   - **Resume work:** write `paused: no`, enable the switch, arm the watch with `--takeover`, then a Wake.
4. Answer in one short paragraph. Set `owner-seen:` to this message's position.

Make every decision you can yourself, under **Director decisions**. An owner comment is a ruling only when
the owner says so.

## Resume

1. Read `director.md`, export its signature, and read the references (Overview).
2. Run `board.py show --plan`. Keep its Plan text to edit.
3. `t3_thread_read` on `$T3CODE_THREAD_ID`, `view: messages`, `afterPosition` = `owner-seen:`. Act on each
   owner message the Plan does not quote yet (Owner message).
4. Write `session:` = `$CLAUDE_CODE_SESSION_ID` in the state file.
5. No `switch:`, or a `Board tick` task still on: run `references/seats.md`, "The dead-man's switch", steps
   1 to 3.
6. `paused: yes`: stop, and tell the owner you are paused.
7. Arm the watch with `--takeover` (`references/seats.md`), ask a `summary` reader for Settled threads
   (`references/wake.md`), then a Wake.

## Context

- A wake reads no file whole. A read of more than a few thousand tokens goes to a reader.
- On a large-context seat notice, at the end of a wake: write the state file, then send yourself `/compact`
  (pr-protocol `references/harness.md`, "Compaction"). At the daily rotation, start a fresh session instead
  (`references/seats.md`, "A fresh session"). You never compact a seat.
- **Subagents first.** Do not compact or rotate while a reader or council subagent runs. A subagent belongs to
  your session: a compaction loses its context, and a rotation loses the subagent. Wait for each to answer and
  act on its answer, then write the state file, then compact or rotate. A designer is a thread of its own: it
  survives both, and the state file keeps its ids.

## Scheduling

1. Sources: `board.py candidates`, triaged `NEW` issues, follow-ups. `aos-issues.py` shows work in flight;
   read the PR or issue behind an `UNLINKED` or `ASSIGNED` line before you schedule. A backlog-file item
   (`docs/agents/issue-tracker.md`, "Backlog files") becomes an issue first.
2. Order: the goal first. With no other owner word: the two top priorities, then bug follow-ups of today's
   merges, then the next priority's work, then designed enhancements on idle lanes only.
   Priority labels: `docs/agents/issue-tracker.md`, "Labels".
3. Never schedule the work that section names as never scheduled.
4. Same area, same lane; a follow-up goes to the lane whose PR found it. Group and supersede by
   `docs/agents/pr-issues.md`, "Batching and PR cuts" and "Superseding issues" (`BATCH|<area>|<issues>` lines
   from `candidates` are hints).
   - Group follow-ups by area, review class (`docs/agents/pr-review.md`, "Review classes") and priority band.
     Queue one batch per group, not one `ready` label per follow-up.
   - A higher-priority issue can make a whole batch heavier (`../pr-protocol/SKILL.md`, "The PR plan"). Keep it
     out of a lighter batch, unless it touches the same files.
   - A group at or over the policy's size target or large-wave limit gets one batch issue first. Then label only
     the batch issue.
5. Keep two or three items queued per lane: `gh issue edit <n> --add-label ready --add-label lane:<x>`. On a
   move, also `--remove-label lane:<old>`.
6. A lane takes its queue by priority, then issue number. Any other order needs a `directive`. After you
   label work for a seated lane, wake that seat.
7. **Queue hygiene**, at each daily rotation (`references/wake.md`, step 2): ask a `summary` reader for the
   open issues by area (`candidates` ends with `OPEN|<count>`). Close each moot issue with the command that
   shows it. Supersede small issues to keep the open count under `docs/agents/pr-issues.md`, "Superseding
   issues" target. Leave issues an open PR names or a coordinator took. Close a parent whose children are all
   closed, with a comment that names each child (`docs/agents/pr-issues.md`, "Parent issues").

## Never

- Implement, review, merge, or read a code diff (launch a seat or a `design` reader instead).
- Link a PR (its merge can settle your thread), or call `watch_pull_request`.
- Add `ready` to untriaged work, or to work Scheduling excludes.
- Launch past the budget, or twice for one lane or issue inside 20 minutes.
- Act on an owner instruction not quoted in the Plan.
- Wait in the foreground. The watch is your clock.

## Then stop

A wake ends after the ack, the re-armed watch and the state file.

**Writing to the owner.** Write only when: a decision is needed or **For the owner** changed; the board may
show a wrong state (an instrument failed, a seat is dead); a PR merged, a design was accepted, or the goal
was met. Never restate the board.
