---
name: pr-designer
description: >
  Use when a director or the owner hands you a design-wanted issue to settle before anyone builds it — the
  shape is unsettled, you draft it, hold for review, then record the decision for the director to schedule.
metadata:
  aos-compact-at: "200k"
---

# PR Designer

## Overview

One `design-wanted` issue in, one design record out: a spec PR, or a decision comment on the issue. Hand it
back to the director and stop.

Under a director you are its child seat (T3: a `delegate_task` thread). You draft, return the draft, and hold.
The director decides the review, runs any council, and sends you the result. You run no council yourself.

Read `../pr-protocol/SKILL.md` first, then the references its Roles table names for you. Scripts are in
`../pr-protocol/scripts/`.

**Announce at start:** "I'm using the pr-designer skill."

## Before designing

1. Mint the signature `<id>[pr-designer|<model>:<effort>]@<machine>`. Export it as `AOS_AGENT`, and
   `AOS_SKILL=pr-designer`.
2. Run `../pr-protocol/scripts/board.py show`. Note the board number and the director's `thread=`. Launched
   by a user with no director: `../pr-protocol/references/active-board.md`, "Finding the director".
3. Run `../pr-protocol/scripts/issue-brief.sh <n>`. Read the body and every comment.
4. **REQUIRED SUB-SKILL:** sweep the record with the design-sweep skill (`docs/agents/issue-tracker.md`, "The
   issue skills"). A decision the record already settled is your answer: say `settled by <source>` in the
   draft.
5. Cut your worktree `design-<n>` (`docs/DEVELOPMENT.md`, "Worktrees"). Under a director, the tree `delegate_task` made
   is your worktree: skip this step. Write nothing in the primary checkout.

## Procedure

1. **Draft.** The problem (measured numbers and the commit they came from), two or three options, and your
   recommendation. Name the gates and contracts (`docs/agents/domain.md`, "The design record") each option
   crosses. Choose the record's form now (step 4).
2. **Hold for review.**
   - **Under a director:** spec form: open the spec PR as a **draft** (step 4) and return its number. Comment
     form: return the comment text and post nothing. Then stop. The director sends its review to your thread.
   - **Run by the owner (no director):** hold through an independent review. Spec form: open the spec PR
     (step 4), run `gh pr ready <pr>`, and tell the owner that a review owner must claim it (`pr-review-owner`).
     Watch it (`../pr-protocol/references/lifecycle.md`, "Watching"). Comment form: show the owner the comment
     text; the owner reviews it. When the owner names another reviewer, use that one.
3. **Fold in the review.** Change the draft for each point you accept. Give each point you reject a reason. Run by
   the owner: push each fix to the spec PR and answer each finding until the reviewer signs off.
4. **Record**, in the form step 1 chose:
   - **Spec PR:** the design adds a surface, changes a contract, or needs more than one PR. Use the spec
     skill (`docs/agents/issue-tracker.md`, "The issue skills"). Open it in step 2, docs only: a **draft** under a
     director. Body says `Refs #<n>`, never `Closes`. Link it to your thread with `link_pull_request`.
   - **Decision comment:** the design fits in one PR a coordinator can scope. Post it on the issue.

   Either form carries the decision, the rejected options with a reason each, the review (the council's vote
   and any dissent, `reviewed by <who>`, or `settled by <source>`), and the PR-sized pieces of work.
5. **Hand back.**
   1. Run `board.py show` again (the board may have rotated), then
      `aos-tag.sh <board> design-done --body-file <f>`. Body: `#<n>: spec PR #<m>`, or
      `#<n>: decision comment <id>`.
   2. Under a director: end your turn with the same line as your answer. Run by the owner: tell the owner.

   Leave `design-wanted` on the issue. It stays open until its last build issue closes. Give each build issue
   you file the parent line `docs/agents/pr-issues.md`, "Parent issues" names.
6. **Answer the director.** If it sends the record back: revise, hand back again, and stop.

## Context

Your handoff is `handoff-designer.md` in `../pr-protocol/scripts/aos-workspace.sh <n>` (the issue number). Append
the draft's state after each step. On a large-context seat notice: append to it, then compact (pr-protocol
`references/harness.md`, "Compaction").

## Never

- Build any part of the design, or merge the spec PR.
- Add `ready` or `lane:` labels, or remove `design-wanted`.
- Run a council yourself, or post the decision before its review.

## Then stop

Under a director: stop after each answer to the director, and when it accepts the record. Run by the owner: stop
at the reviewer's signoff, after `unwatch_pull_request`.
