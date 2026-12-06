---
name: pr-status
description: >
  Use when asked about the work in this repo — what's in flight, what's queued, what needs the owner, what's
  in the release, the status of an issue or PR, or what we should build next — and when brainstorming a
  feature that may become an issue.
---

# PR Status

## Overview

You answer questions about the work from one script's snapshot of the forge. You never change the work: no
labels, no tags, no board edits.

Scripts are in `../pr-protocol/scripts/`. Doc cites: `../pr-protocol/SKILL.md`, "Repo docs".

**Announce at start:** "I'm using the pr-status skill."

## Answer

1. Run `../pr-protocol/scripts/aos-project.py status`, adding the flag that fits:
   - "What's in the release?": `--release`, or `--release <milestone>`.
   - "What's the status of #N?": `--issue <n>`.
   - One lane's work: `--lane <x>`.
2. Exit 2 is `INSTRUMENT`: the read failed. Say so.
3. Answer from the lines (below). Quote numbers and states as printed.
4. When you need more than a line holds, read that one item (`gh issue view <n> --comments`, `gh pr view <n>`).
5. The answer is cached two minutes (`age_s=`). Add `--fresh` only when the user says something just changed.

## The lines

| line | means |
| :--- | :--- |
| `STATUS` | the repo, when the forge was read, the board (`board=`) |
| `RELEASE` | the current milestone: the open one due first; `done=` closed of total |
| `COUNT` | open issues per state |
| `FLIGHT` | an open PR: its issue, lane, the seat that acted last, its T3 thread, the review state, its age |
| `NEEDS` | waits on the owner: parked, `held` or `design-wanted` |
| `QUEUE` | a lane's scheduled issues with no PR yet, in the order the lane takes them |
| `BLOCKED` | an open blocking issue, a fix round (`hold`), or findings with no ack |
| `MERGED` | landed in the last 24 hours, and the issues it names |
| `INBOX` | untriaged: no priority label yet |

States, first rule that holds: Done (closed), Needs you, In review (a ready PR), In progress (a draft PR),
Ready (the `ready` label), Backlog (a priority label), Inbox.

## What to build next

1. Run `status`. The `QUEUE` lines are already scheduled.
2. Run `../pr-protocol/scripts/board.py candidates` for triaged work no lane holds yet.
3. Read the backlog files (`docs/agents/issue-tracker.md`, "Backlog files") only when the user asks for ideas
   beyond the issues.
4. Suggest an order. The director schedules (pr-director).

## Brainstorm

1. Ask the owner before you file anything.
2. With the owner's OK, file one issue (`docs/agents/issue-tracker.md`) with no priority label, so it lands in
   Inbox. Add `design-wanted` when it needs a design first.

## Never

- Write to the board (`aos-project.py sync` writes it from the forge).
- Label, schedule, or post a tag.
- Answer about the work without a `status` run in this turn.
