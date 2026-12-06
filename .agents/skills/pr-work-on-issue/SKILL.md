---
name: pr-work-on-issue
description: >
  Use when told to work on, fix, implement or pick up a GitHub issue, to
  take an issue through review and merge, or to fix a bug or build a
  feature that has no issue yet.
metadata:
  aos-compact-at: "200k"
---

# PR Work on Issue

## Overview

The entry seat for one issue: pick a mode, then run `pr-coordinator` (Land) or `pr-implementer` (Build). Protocol:
`../pr-protocol/SKILL.md`. Scripts: `../pr-protocol/scripts/`.

**Announce at start:** "I'm using the pr-work-on-issue skill."

## Ask first

1. Pick the mode:
   - "implement and land", "fix and land" or "build and land", on one issue: **Build, then land**.
   - "land", "merge", "ship" or "through review": **Land**.
   - "stop at the PR", "build only", "just implement", or a dispatched seat: **Build**.
   - Neither: ask once, first, and wait: "Build only (stop at a ready PR), or land it (review and merge)?"
2. No issue? File one (`docs/agents/issue-tracker.md`) with the user's words as its body.

## Land

1. Run `../pr-protocol/scripts/board.py show`. With `live=yes`, send the director "land #<n>"
   (`../pr-protocol/references/active-board.md`, "Finding the director"), tell the user, and stop. In **Build, then
   land**, run Build steps 1 to 8, send the director the PR to adopt, then run `t3-thread.py done` under T3.
2. Load `pr-coordinator` with this issue as its queue (its handoff: pr-coordinator, "Handoff", an issue queue).
   Run its Setup with no monitor yet, then its Stage 1. In **Build, then land**, skip Stage 1: run Build first
   (steps 1 to 8), then come back here with that PR, and export the coordinator signature and
   `AOS_SKILL=pr-coordinator` again.
3. Arm one monitor on this issue's PRs:
   `AOS_SWEEP_STATE="$(../pr-protocol/scripts/aos-workspace.sh fleet)/sweep-issue-<n>.state"
   ../pr-protocol/scripts/pr-sweep.sh --poll 300 --pr <pr>`. A split opens another PR: restart with one more
   `--pr`, same state file. On `WATCH-END|rearm`, arm it again (pr-protocol `references/harness.md`, "Long
   watches").
4. Route with Stage 2. Run Stage 3 at the first `READY`. In **Build, then land**, this seat is the implementer:
   every dispatch to it (a BLOCKS, a conflict STOP, a generated-path reopen) is `pr-implementer`, Fix rounds, run
   here with `AOS_SKILL=pr-implementer` on each post. Review and merge stay with other seats.
5. On `WATCH-ERROR pr-not-in-sweep:<pr>`, run `gh pr view <pr> --json state`:
   - `OPEN`: restart with `AOS_SWEEP_MAX_PRS` above the open PR count.
   - `CLOSED`: read its last comment and tell the user why.
   - `MERGED` or `CLOSED` with another of the issue's PRs open: restart without that `--pr`. None open: step 6.
6. Stand down: stop the monitor, then follow the coordinator's Handoff (it ends with `t3-thread.py done`).

## Build

1. Mint `<id>[pr-implementer|<model>:<effort>]@<machine>` as `AOS_AGENT`; export `AOS_SKILL=pr-implementer`.
2. Under T3, run `../pr-protocol/scripts/board.py show`. With `live=yes`, end your last answer with
   `followups: #n, #m`, `followups: none`, or one `followups:` line per follow-up with no issue yet
   (`../pr-protocol/references/active-board.md`, "Finding the director").
3. Run `../pr-protocol/scripts/issue-brief.sh <n>`.
4. Check every claim in it against the code. Wrong: say so on the issue and stop. A decision only the user can make:
   ask in one paragraph. Any other decision: make it, and state the assumption in the PR body.
5. Claim: `../pr-protocol/scripts/aos-claim-issue.py <n> --branch issue/<n>-<slug>` (`--refs` if the issue outlives
   the PR). Non-zero exit: `../pr-protocol/references/tags.md`, "Issue claims". Under T3, link the `LINK|` URL to
   this thread.
6. Cut your worktree on `issue/<n>-<slug>` with no `--base` (`docs/DEVELOPMENT.md`, "Worktrees").
7. Load `pr-implementer`. Follow its Build steps 2 to 4, its Handoff after every push, and its Never list. First
   push: `git push -u origin issue/<n>-<slug>`.
8. Write the PR body under the claim's `Closes #<n>` (or `Refs`) line: every changed file, what you verified and
   assumed. Closing keyword on that line only (pr-implementer, Build step 5). Run `gh pr ready <pr>`, then
   `../pr-protocol/scripts/check-closing-intent.sh <pr> --expect '<n>'` (no `--expect` when the body only `Refs`).
9. A part a subagent builds later gets its own linked draft before an earlier part lands:
   `aos-claim-issue.py <n> --branch <name> --refs`.

Report one line (PR, head oid, each check's result line). A dispatched seat stops here. Otherwise ask: "PR #N is
ready. Hold it through independent review (default), or stand down?"

- **Hold**, or no answer:
  1. With `live=yes`, send the director the PR to adopt. Otherwise tell the user a review owner must claim it
     (`pr-review-owner`).
  2. Watch the PR (`../pr-protocol/references/lifecycle.md`, "Watching"). This replaces `pr-implementer`'s "Arm no
     monitor".
  3. On each finding, run `pr-implementer`, Fix rounds.
  4. At signoff, stop the watch and report; the merge is the user's or a coordinator's. Under T3, run
     `t3-thread.py done "<status>"` (pr-protocol `references/harness.md`, "Done").
- **Stand down**: write the handoff (`pr-implementer`, Handoff). Under T3, run `t3-thread.py done "<status>"`.

## Context

After a seat notice, at a safe point: append to the handoff of the role you run, then compact (pr-protocol
`references/harness.md`, "Compaction").

## Never

- Close the issue yourself when the PR says `Closes`.
- Watch or route a PR that is not this issue's.
- Start a second coordinator beside a live director.
