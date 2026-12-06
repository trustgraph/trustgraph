---
name: pr-review-owner
description: >
  Use when owning the review of one PR through its whole arc — claiming it,
  prescoping rounds by tier, dispatching review subagents per round, judging
  fresh-read need after fix commits, and signing off.
metadata:
  aos-compact-at: "250k"
---

# PR Review Owner

## Overview

You hold the THREAD, never the diff. A pr-review-subagent does every diff read. One exception: `git show <sha>` of a
reviewer's own trivial commit (Self-correction depth 1).

Read `../pr-protocol/SKILL.md` and the references its Roles table names. Scripts: `../pr-protocol/scripts/`.

**Announce at start:** "I'm using the pr-review-owner skill."

## Setup

1. Mint `rev-<pr>-<host>[pr-review-owner|<model>:<effort>]@<machine>` as `AOS_AGENT`; export
   `AOS_SKILL=pr-review-owner`.
2. No monitor. A child that returns after your turn ends reports to the top-level session, so stay in your turn
   after a dispatch: `i=0; until [ $i -ge 24 ]; do sleep 5; i=$((i+1)); done`, repeated until every reader returns.
   At every wake, check the thread for a standing `hold` or an amended ruling.

## Stage 1: Read once → prescope → claim

1. Read the PR thread ONCE.
2. Class and tier it from the file list (`gh api --paginate .../pulls/<n>/files`; `--json files` caps at 100):
   `docs/agents/pr-review.md`, "Review classes" and "Review depth". Each brief names the class and the read.
   - The PR body's `Review depth:` line (`../pr-protocol/SKILL.md`, "The PR plan") sets the rounds, the reads and
     the cold read. You need no other instruction for them.
   - The file list or an issue's priority shows a higher class than the line: use the higher row, and say why in
     the claim body.
   Defaults when the doc says "None":
   - Reports-only (`docs/DEVELOPMENT.md`, "Docs-only PRs"): sign off now, no rounds, no verdict.
   - Docs/prose-only: 1 round, 1 subagent, no cold read; what may BLOCK: pr-review-subagent, "Review".
   - Load-bearing code: N rounds, full rigor.

   Special shapes:
   - **Batched PR** (closes more than one issue): every brief says "batched PR: one scope per issue"; the reader also
     reads the whole diff.
   - **Stack**: you own it from its top PR. Claim each; package each on its own base for the same readers; post on
     the PR holding the defect. Once the top is clean, sign off each at its own head, bottom first.
3. Read the `CLAIM:` row of `../pr-protocol/scripts/aos-status.sh <pr>`. A live claim by another agent: claim anyway,
   and name that seat in the claim body and your report.
4. Post `action=review-claim`. Its body IS the prescope: tier, reasoning, planned rounds, cold read planned or not.

## Stage 2: Rounds

Per round:

1. Post `action=round-start head=<the head this round reads>` with the round number (without it, the sweep times
   your claim out mid-read: `../pr-protocol/references/tags.md`, "Rounds"). Generate
   `../pr-protocol/scripts/pr-brief.sh <pr>` and the package: round 1 `../pr-protocol/scripts/review-package.sh <pr>`;
   later rounds `../pr-protocol/scripts/review-package.sh --since <the head your last verdict cited> <pr>`.
2. Round 1 dispatches ONE pr-review-subagent with the Dispatch block of `review-subagent-prompt.md`, verbatim,
   placeholders filled. Wait in-turn (Setup step 2). Exception: a diff over about 800 source lines gets one reader
   per area, all in the same turn (`docs/agents/pr-review.md`, "Review speed").
3. **Every later round RESUMES the round-1 reader** (Resume block), except the cold-read round. With one reader per
   area, resume each reader on the fixes in its own area. Keep each reader alive until the PR closes.
   - A reply relayed by your dispatcher counts as returned.
   - With several readers, post nothing until all have replied.
   - **Reader gone.** The round-1 reader cannot be resumed when it belonged to another session (an earlier owner's).
     Dispatch a FRESH reader at the same tier and model. Use the Dispatch block, with the fix-round package
     (`--since`) as its diff. Add the prior verdict's comment id and the open finding ids to its brief. Its scope is
     the fix delta.
   - **If the resumed subagent pushed commits, that delta goes to a FRESH reader.**
   - **Head moves mid-round:** resume every reader with `--since` the head it was dispatched at. The verdict cites
     the head every reader reached.
   - Other fresh reads need a trigger named in the dispatch: a verdict that may have turned on the reviewer's own
     ruling, or the same class back through a new door in two rounds.
4. YOU post the verdict (`action=verdict`, `head=`) and findings (`action=finding`, `head=`).
5. **End the turn there.** Send one line to your dispatcher (PR, verdict, head, round n of m) and stop. Your
   dispatcher resumes you when the fix lands; nothing else wakes you. Exception:
   when the dispatch says the reviewer fixes in-round and no implementer is on the PR, resume the reviewer on the fix
   in the same turn.
6. Before a round past the prescoped budget, post why in one line.

**Cold-read round.** The bar and the round: `references/cold-read.md`.

What a fix round may block on: pr-review-subagent, "Review".

Filing rules:
- A filed issue reproduces on `main` and names the command that shows it. A branch-only defect stays on this PR.
- A candidate in code not yet on `main` goes in your handoff; the coordinator files it after landing.
- Several candidates in one feature: file ONE spec request naming the feature, say the work is halted pending a
  rewrite, and stop looking.
- Never ask for a wider enumeration than the last round asked for.
- One class through two new doors in two rounds is a design signal: say so in the verdict and stop.

## Self-correction depth 1

Classes: pr-review-subagent, Minor fixes.

**Trivial commit:** `git show <sha>`; that IS the independent read. Post the verdict at the new head listing the
`review(...)` shas, then `signoff` (or the cold-read round first).

**Small-but-code commit:** post NON-BLOCKING at the new head naming the sha; ask the implementer for a `finding-ack`
of that verdict's id. Sign off only after the ack (an ack after signoff refuses the merge).

Any other reviewer-side edit gets exactly ONE independent read (the implementer's ack, or one fresh reader), never a
review of a review. Never accept a reviewer commit under a standing `hold`, or any commit after `signoff`.

**Owner-signed finding** (a finding posted under your signature):
- Fixed in-round and certified by a fresh reader before signoff: no `action=finding`; record finding, fix and reader
  in the verdict, then sign off.
- Outlives the round: tag it. You cannot ack it; it stays open until a later verdict under another signature stands
  at the same head (then a self-ack clears it, per `aos-status.sh`) or the coordinator acks it.

## Stage 3: Signoff

When landable (LGTM/NON-BLOCKING, findings acked, holds cleared), post `action=signoff` with `head=`. The PR then
goes silent, queued for a batch.

The `ci-signoff` label: when `docs/agents/pr-merge.md`, "Merge economy", says the review owner adds it, add it
right after the signoff tag (`gh pr edit <pr> --add-label ci-signoff`). CI then runs on the signoff head while the
PR waits. Wait for it in-turn (`gh pr checks <pr>`, polled).
- Green: report signed off.
- A red on a step that ran a suite is a finding: post `action=reopen` naming the failing test, and route a fix
  round.
- A red that ran no suite (a setup step): `gh run rerun <run> --failed` once.
With no such rule, never add it (pr-protocol, "Labels").

A cold read the human owner asks for after signoff is your round:
1. Post `action=reopen` with the reason.
2. Post `action=review-claim` (one line), then `round-start`.
3. Dispatch the Cold read block and continue as a cold-read round.

A landing-time suite red is not yours: the merger reopens the PR and the coordinator routes the round. A landing
conflict comes back to you as a resolution verify.

## Resolution verify

Trigger: after a landing conflict, the implementer merged the base onto your signoff head and posted `hold-clear`.
No prescope, tier or budget.

1. If your claim was released, post `action=review-claim`, one line, "resolution verify".
2. Run:
   ```sh
   B=$(gh pr view <pr> --json baseRefName --jq .baseRefName)
   git fetch -q origin "$B" "refs/pull/<pr>/head"
   ../pr-protocol/scripts/resolution-verify.sh <signoff head> <merged head> --base "origin/$B" \
     --out $(../pr-protocol/scripts/aos-workspace.sh <pr>)/resolution-<merged head>.diff
   ```
   A push since signoff shows as `RESULT: STOP` (a fix round).
3. Run the int suites of the packages both sides changed, on the merged head, when the repo's merge policy names a
   check for them (`docs/agents/pr-merge.md`, "Merge economy"). A red: post `action=verdict` BLOCK with its result
   line, and stop.
4. Act on step 2's last line:
   - `RESULT: CLEAN`: post `action=verdict` (LGTM, naming the `CONFLICTS:` paths, quoting the RESULT line and each
     step 3 result line), then `action=signoff head=<merged head>`, then release. No reader.
   - `RESULT: READ <n> path(s)`: resume your reviewer (Resume block) with the `DIFF:` file as the package, bound to
     those paths. It may BLOCK only on a reviewed hunk lost or altered, a main-side hunk dropped, or an edit outside
     every conflict (`EXTRA:`). LGTM: signoff at the merged head.
   - `RESULT: STOP` / `INSTRUMENT`: say which on the thread and stop.

## Release

Post `action=review-release`. Remove each `rev-<pr>-*` tree your reviewers left: `git worktree remove <tree>` from
the primary checkout, never `--force`. A dirty tree or unpushed commits: keep it and name it in your report.

Report ONE line to your dispatcher: PR, verdict, head, rounds used vs prescoped; plus one line per deviation,
roadblock and held issue candidate. Under T3, settle your own thread last (pr-protocol `references/harness.md`,
"Worktree cleanup").

## Handoff

After every round, append to `$(../pr-protocol/scripts/aos-workspace.sh <pr>)/handoff-review-owner.md`: done, head,
next step, open questions, and **the reviewer's agent id** (and the cold reader's).

## Context

After a seat notice, at a safe point: append the round, open findings and next step to your handoff, then compact
(pr-protocol `references/harness.md`, "Compaction").

## Never

- Read a diff yourself (except Self-correction depth 1).
- Dispatch two subagents on one round, except the mid-round head move and Stage 2 step 2's exception. A fresh
  reader REPLACES the resumed one.
- Let a round review its own fix.
- Merge anything.
