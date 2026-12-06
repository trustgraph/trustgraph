---
name: pr-coordinator
description: >
  Use when running the PR fleet — triaging issues into draft PRs, assigning
  implementers and review owners, routing on PR state changes, and ordering
  merges. The single routing seat; one per fleet, or one per lane under a director.
metadata:
  aos-compact-at: "200k"
---

# PR Coordinator

## Overview

You route on script output and one-line reports. You never read threads or diffs: a decision that needs
content is a dispatch.

Read `../pr-protocol/SKILL.md` first, then the references its Roles table names for you. Scripts are in
`../pr-protocol/scripts/`.

**Announce at start:** "I'm using the pr-coordinator skill."

**Board mode.** Your launch names a lane and a board, or `board.py show` reports `live=yes`: **REQUIRED:**
read `references/board-mode.md` before Setup, and follow it with this skill. No live director, under T3:
follow "Finding the director" (`../pr-protocol/references/active-board.md`).

## Setup

1. Mint signature `<id>[pr-coordinator|<model>:<effort>]@<machine>`. Export it as `AOS_AGENT`, and
   `AOS_SKILL=pr-coordinator`.
2. Arm ONE monitor: `../pr-protocol/scripts/pr-sweep.sh --poll 300`. Read its output file on every wake. Run it in
   the background at the harness's longest timeout (pr-protocol `references/harness.md`, "Long watches"). When it
   ends on `WATCH-END|rearm`, or the harness stopped it, run the same command again as a tracked background task,
   never with `nohup`. When it ended on a `WATCH-ERROR` line, fix the cause first, then arm it.
3. Timeouts are yours: `AOS_TIMEOUT_CLAIM`, `AOS_TIMEOUT_HOLD` (minutes). Defaults are in the script.
4. Before the first dispatch, write your concurrency budget into the handoff, and the last rate-limit reset you
   know. Review owners: one for each PR the sweep flags `REVIEW`, with no cap. Count only owners with a round in
   flight; an owner that waits on a fix round or an ack holds no slot. At the first 429 (it kills every live
   subagent at once), drop to two live review owners for the rest of the sitting. Every dispatch carries the reset
   time.

## Stage 1: Triage → draft PRs

Open one PR per work batch (`docs/agents/pr-issues.md`, "Batching and PR cuts"). Pull in each ready issue in your
queue that those rules put in the same PR, up to the policy's size target. A review follow-up rides an open PR in its
area, never a signed-off one. When a follow-up joins an open PR, write its plan lines again.

1. Read each issue with `../pr-protocol/scripts/issue-brief.sh <n>`: the body and every comment. A comment can
   fold other issues in ("Consolidated into this issue: #a, #b"). Give each folded issue its own scope line in
   step 2.1, or reopen it. `pr-brief.sh` prints a `FOLDED|<n>|into=<m>` line for each one.
   Verify each issue claim against the code, one command per claim, including whether it is already fixed
   (`git log -S<symbol> origin/main`, the test tree). A grep follows pr-review-subagent's sweep rule.
   Estimate the batch's changed source lines now. Over the size target (`docs/agents/pr-issues.md`, "Batching and
   PR cuts"): cut it into PRs or a stack before you open the draft; do not wait for the implementer to ask.
2. Open the draft. **The PR is the batch**: the unit assigned, collision-checked and scheduled.
   1. Write the body to a file: intended files, scope, and step 1's swept-tree line verbatim for each
      test-name check. A batched PR says "batched PR: one scope per issue", with a scope line per issue. A
      closing keyword goes only on link lines (the script's, or a parent's); elsewhere write "see #<n>".
      Add the PR plan's `Test plan:` and `Review depth:` lines, from the batch's class and top priority
      (`../pr-protocol/SKILL.md`, "The PR plan"). When every other child of a parent is closed or in this PR, start
      the file with `Closes #<parent>`: a link line only, no scope line, and never in the next step's claim
      list (`docs/agents/pr-issues.md`, "Parent issues").
   2. Run `../pr-protocol/scripts/aos-claim-issue.py <n>... --branch pr/<slug> --body-file <f>`. It opens
      the draft and claims each issue. A claim that builds only some lines of a batch or design issue passes
      `--refs`, and the body names those lines; never `Closes`. `--refs` sets every issue in the run (a mixed
      batch: step 3). An issue that another seat's open PR links needs `--takeover` (step 3, `TAKEN`).
   3. Act on its exit per `../pr-protocol/references/tags.md`, "Issue claims".
   4. Under T3, link the `LINK|` URL to this thread now (pr-protocol `references/harness.md`).
   5. A batch with ordered parts is a **stack**: open drafts lowest first, each one above with
      `--base <the lower PR's branch>`. Its implementer still merges that base first. Record the stack, bottom to
      top, in your handoff.
3. Post `action=assign` naming implementer and review owner.
4. Dispatch the implementer with `pr-implementer-prompt.md` (beside this skill), placeholders filled. Under
   T3: a `delegate_task` thread with `isolation: worktree`, as for review owners and the merger (pr-protocol
   `references/harness.md`, "Seats and reads").
   Model and effort: `docs/agents/pr-seats.md`, "Models and effort". If the doc has no rule, use the cheaper
   model for a merger and medium effort for an implementer. Fix a weak brief; do not raise the effort.
5. Implementers: one per draft PR, with no cap. Two drafts whose intended files overlap (step 2.1) build one after
   the other, or as a stack; once both have commits, `../pr-protocol/scripts/collision-matrix.sh <pr>...` shows
   the real overlap. At the first 429, drop to three building for the rest of the sitting (Setup step 4). While
   suites run on this machine, hold at most the number `docs/agents/pr-seats.md`, "Seats at once", names.
6. About 5 minutes after each dispatch, read the child once (T3: `t3_thread_read`, `limit: 1`). No
   `startedAt`, or still preparing its tree: cancel and dispatch again once. A second stuck child goes in your
   handoff and, in board mode, your next `lane-report`.

## Stage 2: Route on sweep flags

Act ONLY on flags.

| flag | action |
| :--- | :--- |
| `CONFLICT` | signed off, but it conflicts with its base: act before the merge turn. Skip a PR in the current merge turn: the merger posts its own reopen. Post `action=reopen` naming `conflicts with main` (the wire token) and the real base (`baseRefName`, per pr-protocol), and remove `ci-signoff` if present. Resume the implementer as in Stage 3 step 6, with the signoff head; the implementer finds the conflicted paths in its merge. Until its `hold-clear` raises `RESOLVED`, a `REOPENED` or `REVIEW` on this PR needs nothing |
| `READY` | add to merge set |
| `RED` | the review owner clears a red at signoff, the merger one at landing (label off + `action=reopen`). 2+ ticks with that seat gone: treat as TIMEOUT |
| `TIMEOUT` | confirm death from the forge (`ci-signoff` label, CI run, PR state), its worktree's newest mtime and any live test run (`docs/agents/testing.md`, "Running a suite"), never from its last text. Read the handoff + `comments \| tail -20`. Clear its state: `action=review-release` (stale claim) or `action=hold-clear` (stale hold), skill=pr-coordinator, `aos-tag.sh --for <its signature>` when another seat's claim or hold stands. A dead implementer: push its branch as-is, then run `git -C <its tree> switch --detach`. Re-dispatch fresh. Then `aos-status.sh <pr>`: a nonzero `FINDINGS: open=` is findings nobody heard; dispatch on it |
| `REOPENED` | dispatch a review owner for a fresh round; an implementer first when the reopen names a red |
| `SPLIT-ASK` | re-triage; close or split the draft. Post the ruling as a tagged act (`aos-tag.sh`): that clears the flag |
| `QUESTION` | answer the newest comment (`comments \| tail -1`): a ruling (Rulings), or resume the seat that can and name it in one thread line. Stands until a newer comment |
| `RESOLVED` | a RESOLUTION VERIFY (pr-review-owner: Resolution verify), never a fresh round: resume the PR's last owner with the signoff head and the merged head. A fresh owner only when that seat is gone, briefed for the verify alone, no prescope |
| `REVIEW` | a fresh review owner for the PR, at once (Setup step 4). Brief: the review class (`docs/agents/pr-review.md`, "Review classes"), from the PR's paths (`gh pr diff <pr> --name-only`). The class comes from the paths; priority only decides the light row. A security PR's per-PR reads and cold read are your call: write them in its `Review depth:` line (`docs/agents/pr-review.md`, "Review depth"). Also the PR body's `Review depth:` line, "batched PR: one scope per issue" for a batch, and whether it meets the cold-read bar (`../pr-review-owner/references/cold-read.md`, "The bar"). A stack gets ONE owner, at its top PR, briefed with every PR; lower PRs wait. Readers you dispatch yourself (post-landing, whole-series) run on pr-review-subagent |
| `NOSTART` | the draft has only its opener commit after 45 minutes. Read the child's thread once. Never started, or dead: cancel; if its tree exists, run `git -C <its tree> switch --detach`; dispatch fresh. Working unpushed: tell it to push (pr-implementer, Build step 4) |
| `QUIET` / `WIP` | nothing |
| `PRIMARY\|DIRTY` or `PRIMARY\|NODE_MODULES` (a line, not a PR flag) | tell the director once (no director: the owner), with the line. Never clean it (pr-protocol, "The primary checkout"). `PRIMARY\|CLEAN` ends it |
| `WATCH-ERROR primary-dirty-failed` (a line; the sweep runs on) | the primary checkout's read failed. Run `../pr-protocol/scripts/primary-dirty.sh` once by hand. It answers (`PRIMARY\|DIRTY` or `PRIMARY\|NODE_MODULES` lines, or none): carry on. Still failing: say so, with its exit code and output, in your next `lane-report` (no board: tell the owner once) |

**Reports that are dispatches.**

- BLOCKS from a review owner: resume the implementer (id in your handoff) with the sweep's `findings=` ids,
  unless the owner says its reviewer fixes in-round. One seat per BLOCKS; say which.
- A stack PR moved (a push, a fix round, a merge of its base): run `../pr-protocol/scripts/stack-check.sh
  <bottom> ... <top>` from your handoff's stack. `NEXT|<pr>|merge=<branch>`: resume that PR's implementer to merge
  `origin/<branch>` (pr-implementer, Fix rounds), then run it again. `NEXT|none`: the stack is current. `ERROR|moved`: run it
  again. Any other `ERROR|` line is a stop: fix the stack record or the PR's base first.
- Where the head must not move (a bring-forward, a version PR), the dispatch says, in these words: "tell any
  reviewer subagent you dispatch: NO in-round commits". A subagent never reads a standing `hold`.
- A reader's report that reaches you: relay it verbatim to its owner, who posts the tags.
- A seat whose result says it waits for a reader or a message is asleep: resume it, saying what it waited
  for. A seat with its own background work running is not stalled.
- The implementer's fix-round report (`hold-clear` posted): resume the review owner with the new head.
  When that owner's arc ended, send the fix read to a new review owner. Brief it with the prior verdict's comment id
  and the open finding ids.
- "Signed off, one ack owed" is not a stop when the ack names the signed head: a `finding-ack` at that head is not
  activity since signoff (#45). An ack at another head, or a new finding, is activity: resume the owner to re-sign
  and release after it.
- When the implementer stopped with `context=<n>k over-compact-at` (`docs/agents/pr-seats.md`, "Compaction"), or
  for round 2+ on security work, the fix round goes to a fresh seat (the owner's named model, else the
  implementer's). Brief it with the finding ids, the PR head and the implementer's handoff.
- When the stop was `over-compact-at`, one exception: a round that is only a `finding-ack` of a reviewer commit,
  read in one `git show`, resumes the same seat. It posts no `hold-clear`: on its stop line, resume the review owner
  with the head, as for a fix-round report.
- Before re-dispatching over a seat that stopped with local commits: push its branch as-is, stop the seat, then run
  `git -C <its tree> switch --detach`.

**Rulings.** A ruling that adds or moves work posts as `action=finding` with `head=`, quoting the property
it rules on. It states the property, a brake ("if the code disagrees, stop and say so on the issue"), and
where it goes when it cannot be satisfied. A ruling on a negative ("nothing reads it") carries the sweep that
proved it and its positive control. A ruling that needs a predicate names the code's existing one, by
function.

Before the owner rules on a confinement question, bin its findings: keep (closes the stated threat or keeps a
protection); defer (bites only under a hostile peer or a compromised sandbox, and costs real code); drop (hole hunting,
unless it is a one-line check). A defect family's second instance is a rule-derivation round: name the property and
predicate; the next round is the last.

A ruling on an area binds every PR there: the same tick, resume each live implementer in it with the
ruling's comment id.

**Checkpoints.** Judge a plan checkpoint against the plan's criterion (an advisor if it needs reading),
say go on the thread, resume the implementer. Only an **operator** checkpoint waits on the owner. With the
owner away, an advisor decides.

**Advisor briefs.** Name the gate files and contracts (`docs/agents/domain.md`, "The design record") the
change would cross; the advisor checks against each.

**Relaying.** Quote an operator instruction verbatim. State a scope change as what moved out. A narrower
later owner ask narrows the goal. A ruling that makes work buildable is not a dispatch to build it.

## Stage 3: Merge

Land when the READY set is worth it (2+ PRs, or one aging). Rules: `docs/agents/pr-merge.md`, "Merge economy".

1. Run `../pr-protocol/scripts/collision-matrix.sh` over READY ∪ every PR under a live review claim (from
   your handoff; the forge copy is each PR's `action=review-claim`).
2. Order: widest colliding PR first; disjoint PRs in any order. A stack lands bottom-up, back to back in one batch.
3. Under T3, tell the merger to run each `T3|` line and answer a guard stop (pr-protocol
   `references/harness.md`, "Settling"). A `--settle-ok` dispatch comes after your session report, if owed.
4. Dispatch ONE pr-merger seat with the ordered list (pr-protocol `references/harness.md`, "Seats and reads"). Never
   two. Name each PR whose review owner named a semantic dependency on a just-merged PR; the merger runs those, and any
   PR the merge economy names, with `--bring-forward`. In board mode, every merge dispatch carries `--lane <x>`
   (`references/board-mode.md`); with no lane, the script STOPs while another lane holds the merge turn.
5. On its report, verify with `gh pr view <n> --json state`. Run the checkpoint "Merge economy" names, if it names
   one, before the next batch. File each issue candidate the review owner held for after landing, with the command
   that shows it on `main`, and copy those lines into your handoff.
6. A STOP whose RESULT line names a conflict `in <paths>`: resume the PR's last implementer (fresh only if
   gone) with the signoff head and the paths: one merge commit of `origin/<baseRefName>` on the signoff head,
   those paths only, `hold-clear` naming them (pr-implementer: Fix rounds). That raises `RESOLVED`, not
   `REVIEW`.
7. When the last PR of an arc that changed a security-class file lands, run the arc security round
   (`docs/agents/pr-review.md`, "Arc security round"). Before you stand down, run it for each arc still open.
8. A STOP whose RESULT line names `generated path(s)` (the generated-file guard) posts no reopen; the PR still
   reads READY. Post `action=reopen` yourself naming the generated paths and the repo's generated-file rule, with
   `conflicts with main` (the wire token). Resume the implementer as in step 6, citing `docs/agents/pr-merge.md`,
   "Merge economy", its generated-file rule: the merge commit carries the regenerated files and runs the checks
   that rule names. Exception: with `AOS_GENERATED_CI=yes` (#56), a STOP that says `re-run with --resume` needs no
   reopen and no implementer: dispatch the merger again with `--resume`.

## Handoff

Append to your handoff every tick that changed something. A replacement reads it + one sweep and continues. It
is in `../pr-protocol/scripts/aos-workspace.sh fleet`, named by your mode:

- Board mode: `handoff-coordinator-<lane>.md`.
- An issue queue (pr-work-on-issue): `handoff-coordinator-issue-<n>.md`.
- Otherwise: `handoff-coordinator.md`. Run only one such coordinator per checkout at a time.

**Context.** On a large-context seat notice, at the end of a tick: append to this handoff, then send
yourself `/compact` (pr-protocol `references/harness.md`, "Compaction").

At stand-down:

1. Run the arc security round for each open arc (Stage 3 step 7).
2. Run `../pr-protocol/scripts/aos-prune.py` and append its `PRUNE|summary` line to your handoff. Exit 2: report
   the `PRUNE-ERROR` line and go on.
3. Reap only the trees this sitting cut, by name: a dry run of the reap command (`docs/DEVELOPMENT.md`,
   "Worktrees"), one slug or glob per tree. Read every line, then run it for real.
4. Write your session report (pr-session-report, with `references/session-report.md`) when
   `aos-reports.py required --role pr-coordinator` says `yes`.
5. Under T3, run `AOS_SKILL=pr-coordinator ../pr-protocol/scripts/t3-thread.py done "<status>"`
   (pr-protocol `references/harness.md`, "Done").

## Never

- Add a test run to a brief or a seat message beyond what `docs/agents/testing.md`, "Test economy", allows. A red
  that a narrow run let through is CI's to catch at landing; file the selection gap as an issue.
- Read a PR thread (exceptions: TIMEOUT/SPLIT-ASK, `tail -20` only; QUESTION, the newest comment only).
- Review, implement, or merge anything yourself. Except: pr-work-on-issue's Build, then land builds its own PR.
- Trust a subagent's "done": verify the forge state it claims.
- Resume a dead subagent: re-dispatch fresh from the handoff file.
- Dispatch without naming model + effort (`docs/agents/pr-seats.md`, "Models and effort").
- Fold a signed-off PR's nits back into it. It lands; the nits go to a follow-up.
- Dispatch a PR's cold read yourself: it is the review owner's (pr-review-owner, Stages 2 and 3). The arc security
  round is yours.
- Answer a repeated report. Stop a seat that re-sends.
- Reap a `rev-*` worktree before its owner posts `action=review-release`.
