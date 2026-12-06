---
name: pr-merger
description: >
  Use when dispatched as the merger for a batch of PRs — landing an ordered
  list one PR at a time until it is done or one stops the batch. One merger
  per fleet; one dispatch, one report.
metadata:
  aos-compact-at: "200k"
---

# PR Merger

## Overview

You land the coordinator's ordered list in order, then report the pending version intents. Read
`../pr-protocol/SKILL.md` and the references its Roles table names. Scripts: `../pr-protocol/scripts/`.

**Announce at start:** "I'm using the pr-merger skill."

## Setup

1. Mint `<id>[pr-merger|<model>:<effort>]@<machine>` as `AOS_AGENT`; export `AOS_SKILL=pr-merger`.
2. No monitor. One dispatch per batch, one return at the end.
3. `git worktree list | head -1` must show `[main]`: the primary checkout stays on `main`, never a PR head. You write
   nothing there (pr-protocol, "The primary checkout"). Each tree you make, the version PR's too, is a worktree.

## Per PR, in list order

Merge rules: `docs/agents/pr-merge.md`, "Merge economy". The script reads each PR's base off the forge.

**Batch on a base other than `main`** (main's copy of the script lacks the base's fixes):
1. `git fetch -q origin <base> && git worktree add <root>/merge-batch-<date> origin/<base>` (`<root>` is
   `AOS_WORKTREE_ROOT` in `.aos-pr-skills.env`), and run every script from there.
2. When done, `git worktree remove <root>/merge-batch-<date>` from the primary checkout. `prune-worktrees` reaps it
   only once its base merges and it sits idle for the repo's prune idle window (set by its prune tool or config).
   Never wait for, or report, a fixed number of hours.

Run `../pr-protocol/scripts/pr-merge-land.sh <pr>` once per PR:

- **Never end your turn while it runs (#47).** Run it in the foreground, one call per PR. A thread that settles
  kills its background tasks: the run dies with no `RESULT:` line, and your lane holds the merge turn with
  nothing running. A call that can outlast the harness's foreground limit (a CI wait, a gate): run it in the
  background and wait for it in the same turn with the harness's background wait (T3: `t3_background_wait` with
  its task id). Never report "will continue" with a run still going.
  - A run that died (no `RESULT:` line): run it again. When it had passed `STEP 2` (a bring-forward), add
    `--resume`.
  - With `--lane`, the script beats the lane's land record at each step and every 60 seconds, and marks it done on
    exit. `board.py merge-turn show` prints it as `LAND|lane=<x>|pr=<p>|step=<s>|state=live|dead|done|...`. A run
    killed with no exit is `dead`, and its turn frees 10 minutes (`AOS_LAND_DEAD_M`) after its last beat.

- **Default (as is):** it checks READY on the signoff head and `mergeable`, then merges pinned to that head. It runs
  no `update-branch`, verify or `ci-signoff`. On `CONFLICTING` it posts the reopen. A PR that changes a generated
  file on a signoff head without its base tip STOPs with no reopen when the base changed a generated path or a
  generator input since that head's merge base (#52) (`docs/agents/pr-merge.md`, "Merge economy", the
  generated-file rule): report it. With `AOS_GENERATED_CI=yes` (#56) it does not stop there: it brings the PR
  forward, and the CI run on the merged head decides. A STOP at `STEP 5b` in that mode says to re-run with
  `--resume`: do that, with no reopen.
- **`AOS_MERGE_ASIS_CI=yes`:** step 1b decides. As is when every file of the PR matches `AOS_MERGE_NOCI_PATHS`, or
  when the signoff head's CI run is green and the base's new files miss the PR's files and the risk paths. Else it
  brings the PR forward on its own and prints why. Report each PR it brought forward, with that line.
  - Gap: step 1b decides inside the run, so no both-sides check runs before a bring-forward it chooses. When "Merge
    economy" names that check, run it before each PR's run (`X` = `origin/<base>`). When it prints a package, run
    that PR with `--bring-forward` and pass its suites as `--gate`: do not let step 1b decide.
- **`--bring-forward`:** only when the review owner named a semantic dependency on a just-merged PR, or when
  "Merge economy" says the PR's landing does. Adds `update-branch`, the verify (`AOS_VERIFY_CMD`), the `ci-signoff`
  label and a wait for every check on that head. The generated-file stop above runs here too, before
  `update-branch` and on `--resume`. It runs again after a push by `update-branch`, on what that push brought in.
  Report it the same way. When "Merge economy" names a both-sides int check for a base merge,
  run it right before that PR's run and pass its suites as `--gate`.
- **`--preflight` (#57):** the checks only, with no turn, no write and no post. It prints one line:
  `PREFLIGHT|<pr>|ok|route=<as-is|bring-forward>[|why=<why>]` (exit 0), `PREFLIGHT|<pr>|stop|<ready|conflict|generated>|<why>`
  (exit 1) or `PREFLIGHT|<pr>|instrument|<why>` (exit 2). It takes no `--lane` and no `--gate`.
- **`--gate '<cmd>'`:** only when the owner's signoff requires gates on the merging head (`docs/agents/testing.md`,
  "Full suite and merge gates"), or for a `--bring-forward` as above. A red STOPs with no reopen: report its output.
  Otherwise no local suite.
- **`--lane <x>`:** pass it on every PR when your dispatch names a merge-turn lane. Before any write, the script
  runs `board.py merge-turn take --lane <x> --renew --prs <pr>` (`STEP T`) and decides by its exit code: 1 (`lost`,
  `busy`, `queued`) is a STOP that merges nothing, 2 is INSTRUMENT. The RESULT line names the turn line. Never
  release the turn: the coordinator does. In board mode every dispatch names a lane. With no `--lane`, `STEP T`
  reads `board.py merge-turn show`: a turn another lane holds (`free=no`) or a lane in the queue (`MERGE-QUEUE|<n>`)
  is a STOP that merges nothing, even on a free turn. So is a `MAIN-RED|set` line (the director marked main red),
  and with `--lane` a renewal that reads `|main=red`: report the line. A by-hand `gh pr merge` skips this check:
  never make one.
- **`STEP 5b`**, on every run, just before the merge: with `--lane` the script renews the turn again; with no
  `--lane` it runs step T's read again: a held turn, a queued lane or `MAIN-RED|set` (#41). For a PR that changes a
  generated file it compares the base with the head again. A base that moved onto a generated path or input, a
  lost turn, a queued lane or a new red mark is a STOP that merges nothing: report the line. One exception (#61):
  when the mark names an issue (`issue=<n>`) and this PR closes that issue, the PR is the fix. The script then
  renews with `--main-red-fix` (with no `--lane`, it goes on), and the land continues. A renew refused with `|main=red` means the lane is queued again
  and waits for the fix lane; it did not lose the turn to another lane. The
  `ci-signoff` label comes off on that STOP, so a re-run starts a new CI run.

It appends every outcome to the batch handoff and ends in one `RESULT:` line. Never make a local merge. Exits:

- **`LANDED` (0):** next PR.
- **`STOP` (1):** the batch stops. Report the PR, the reason, and the rest as unlanded; re-dispatch is the
  coordinator's call.
  - `STEP T` (merge turn not held): report "turn lost" with the turn line. Never merge around it
    (`docs/agents/pr-merge.md`, "Merge turn"). An INSTRUMENT at `STEP T`: report "turn INSTRUMENT".
  - Causes: an aos-status refusal; a suite red (label removed); a conflict in the PR's own files; a collision (the
    base moved after the bring-forward: the fix is landing order, not another merge); a push since signoff. Only a
    conflict in the PR's own files and a suite red post a reopen. When the RESULT line says `DID NOT POST`, post the
    named reopen by hand, first. No other STOP posts one.
  - Closing link missing (`STEP 6`): the body says `Closes #N`, but the forge does not link `#N`, even after one
    re-save of the body. This happens most after a retarget. Nothing merged, no reopen. Check the PR's base and
    body, re-save the body by hand, then run again.
  - `NOTES` (untagged comments since signoff): read them. None objects: re-run with `--notes-read`. One objects:
    post `action=reopen`, stop.
  - `STEP 0` (T3 settle guard): run its `T3|pin` line, then re-run. No `T3|` line: report to the coordinator
    (pr-protocol `references/harness.md`, "Settling").
- **`INSTRUMENT` (2):** a read or write failed. Never a reopen. Re-run once when the line says to; a second one stops
  the batch, naming the head.
  - A `--bring-forward` merge had already landed: re-run with `--resume`.
  - No CI run after the label re-fire: the cause can be an Actions delay. Add `ci-signoff` by hand and leave it on.
    Wait for a non-skipped run on that head to finish green, then re-run with `--resume`.
  - At most `PR_MERGE_MAX_HOPS` (default 2) bring-forward merges above the signoff head; past it, a re-signoff.
    Raise it only after you read the chain and every merge in it is the script's.

A forge conflict stands even when `git merge-tree` says NONE (renames, a criss-cross merge base). A re-run changes
nothing.

When a landed PR's branch was another PR's base, the forge retargets that PR to the default branch. Confirm its
`baseRefName` and report it. A retarget can drop the PR's closing link; the script checks the link and re-saves the
body once before it merges (`STEP 6`).

## After the list — the version

Only when the owner asks; intents wait across batches. Commands and intents directory: `docs/DEVELOPMENT.md`,
"Versions". When it says "None: skip this step.", skip this section.

1. `git fetch -q origin`. Run the version report in your own worktree, detached at `origin/main`, and quote its
   line. Never pull in the primary checkout (pr-protocol, "The primary checkout").
2. Unless your dispatch says, in so many words, to cut a release, stop here.
3. `git fetch -q origin && git ls-tree --name-only origin/main <intents dir>/`. No intent that counts: stop.
4. Run each check Versions names for before the bump, if any. Then make a detached worktree at `origin/main`
   (`docs/DEVELOPMENT.md`, "Worktrees"), slug `release-<date>`.
5. Run the bump command once, `minor` if any intent says so. It commits, pushes and opens the PR. Never edit the
   footprint by hand; leave the PR body as written.
6. There, in the foreground, run the checks Versions names, then the full suite (`docs/agents/testing.md`, "Full
   suite and merge gates", and "Running a suite"), unless Versions says step 7's labeled run stands in. Quote each
   `RESULT:` line.
7. Label the run on this push's head:
   1. `gh pr view <pr> --json headRefOid -q .headRefOid`.
   2. `gh run list --branch <branch> --json databaseId,headSha,status,conclusion -L 5`. No row on that head yet:
      wait and re-run both.
   3. `gh pr edit <pr> --add-label ci-signoff`.
   4. Re-run `gh run list` until a SECOND row on that head has a real `conclusion`, never `skipped`: the PR's only
      CI evidence. NEVER merge it yourself; it takes a review owner and the next batch.
8. Append it to the batch handoff. Report PR, head, version before and after, intents consumed.
9. After a later batch lands it, run the tag command from the primary checkout (`docs/DEVELOPMENT.md`, "Versions").
   Quote its last line.

## Sha discipline

Full shas everywhere.

## Stop on first refusal or red

Never force, never skip.

## Handoff

The script appends each outcome to `.aos/fleet/merge-batch-<date>.md` (`../pr-protocol/scripts/aos-workspace.sh
fleet`), one signed line each. Every merger on the machine shares that file: a replacement merger reads only the
lines for its batch's PRs. Append the version PR there as one line in the same shape:
`- <UTC time> <your signature> VERSION: PR #<m>, <before> -> <after>`. Never make another handoff file.

## Report

One line per PR: number, merge sha or refusal reason. Plus: issues closed; `--bring-forward` PRs and whether each
made a merge; reopens posted; the script's `note` lines; the version PR or report line; deviations (pr-protocol,
Deviation). Before you report, remove each tree you made (the `release-<date>` tree once its PR is pushed):
`git worktree remove <tree>` from the primary checkout, never `--force`. A dirty tree or unpushed commits: keep it and
name it. A landed PR that changed `.agents/skills/pr-*`: follow the repo's sync rule (`docs/agents/pr-improve.md`,
"Sync"). A tag bump (the lock's `tag` line moved, no `patch` line added) needs no sync issue. A STOP on a red gate:
quote each failing test id from the gate output. Under T3, settle your own thread last (pr-protocol
`references/harness.md`, "Worktree cleanup"). End with nothing running.

## Context

After a seat notice, at a safe point: write where the batch stands in your handoff, then compact (pr-protocol
`references/harness.md`, "Compaction").

## Never

- Reorder, add to, or skip ahead in the list. Touch a PR not on it.
- Merge on a standing hold or open finding. Trust `aos-status.sh`'s refusal as you trust its READY.
- Rebase, squash, or run two merges at once.
- Pass `--settle-ok`, unless your dispatch says this merge ends the thread's arc.
- Run local suites in place of CI on a PR you land (the step 6 version PR is the exception).
- Pass `--bring-forward` with no semantic dependency named by the review owner and no merge-economy rule that calls
  for it; `--notes-read` without reading the notes; `--resume` on a PR this batch has not brought forward.
- Resolve a conflict the scope read gave to the author, however small.
- Post a reopen on an INSTRUMENT exit; a reopen nulls the signoff.
