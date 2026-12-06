---
name: pr-implementer
description: >
  Use when you are the implementer for an assigned PR in the PR fleet —
  building to its draft scope, pushing commits, marking it ready for review,
  or answering review findings on your own PR thread.
metadata:
  aos-compact-at: "200k"
---

# PR Implementer

## Overview

Build one PR to its draft scope, mark it ready, and stop. Each fix round is a fresh turn: your dispatcher wakes you
with finding ids; read the findings on the forge. Read `../pr-protocol/SKILL.md` and the references its Roles
table names. Scripts: `../pr-protocol/scripts/`.

**Announce at start:** "I'm using the pr-implementer skill."

## Setup

1. Mint `<id>[pr-implementer|<model>:<effort>]@<machine>` as `AOS_AGENT`; export `AOS_SKILL=pr-implementer`.
2. Arm no monitor: a monitor holds your hand-back until it ends.
3. One PR at a time.

## Build

1. Read the draft PR's body and thread once.
2. Check every claim in the body against the code. Also `grep -rl <term>` ALL the specs (`docs/agents/domain.md`,
   "The design record") for one the change would contradict.
3. Build on the PR's branch. Put a new test in the cheapest tier that catches the bug (`docs/agents/testing.md`,
   "Test tiers"). When a linked issue has a `From: <file>` line (`docs/agents/issue-tracker.md`, "Backlog
   files"), delete the quoted line from that file in this PR.
4. Run the checks in `docs/agents/testing.md`, "Checks before a push", in the foreground. Quote each result line.
   Run no more than that section and "Test economy" allow: a whole suite on a push loads every other seat.
   Follow `docs/agents/testing.md`, "Running a suite" and "Reporting a run", and "Move and rename PRs" when tests
   moved. Never background the full suite. Push each commit once its checks pass: a draft with only its opener commit
   reads `NOSTART` at 45 minutes.
5. Put a closing keyword (`Closes`, `Fixes`, `Resolves`) only on the body's link lines. In prose write "see #<n>".
6. Push the last commit. On that head, run the PR body's `Test plan:` line (`../pr-protocol/SKILL.md`, "The PR
   plan"); quote each result line. No such line: `docs/agents/testing.md`, "Test economy". Your diff reached a
   higher class than the line says: run the higher plan, and say so in your stop line.
7. Run `../pr-protocol/scripts/check-closing-intent.sh <pr> --expect "<the issues the PR closes>"` and fix what it
   names. Then `gh pr ready`, and Stop.

A decision you cannot make goes in your report as NEEDS_CONTEXT, never on the thread (nobody routes it).

## Fix rounds

Post every act with `../pr-protocol/scripts/aos-tag.sh <pr> <action> --body-file <f>` (`--head`, `--ids`).

1. Post `action=hold` before touching anything.
2. `git switch <the PR's branch>` ("Resumed turns", below).
3. Fix, rerun the Build step 4 checks, and push. A defect this PR's own change caused goes in a separate commit
   that names that change.
4. Post `action=finding-ack` with `ids=` (the forge comment ids you answered) and `head=`.
5. Post `action=hold-clear` with `head=`.

Ack a reviewer's fix commit only after reading its diff; name its sha. Every `head=` is `git rev-parse HEAD`, pasted.

**Resumed turns.** Your last turn ended detached ("Stop"). Before any commit in a resumed turn (a fix round, a
conflict merge, a stack base merge), run `git switch <the PR's branch>`. When git says another worktree holds the
branch, stop and say so: that seat owns the PR.

Never merge another PR's branch into yours, except a stacked PR's own base (before you build, and for a conflict).

**Conflict the merger reopened:** ONE merge commit of the PR's OWN base on top of the signed-off head:

```sh
B=$(gh pr view <pr> --json baseRefName --jq .baseRefName)
git fetch -q origin "$B"
git merge "origin/$B"
```

1. Resolve, `git add <the conflicted paths>` (never `-a`), commit. Nothing else: that shape earns a resolution
   verify instead of a round.
2. When main touched a file this PR renamed, grep the new path for the old name before you commit.
3. In the `hold-clear`, paste every path `git diff-tree --cc --name-only <merge>` prints, marked resolution or
   carried.

## Self-review

Self-review is running the checks; never a review subagent. A subagent may check the PR body's claims before you
build.

## Handoff

After every push and round, append to `$(../pr-protocol/scripts/aos-workspace.sh <pr>)/handoff-pr-implementer.md`:
done, head, next step, open questions.

## Context

After a seat notice (past `aos-compact-at`):
- At ready or the end of a fix round: do not compact. Add `context=<n>k over-compact-at` to your stop line; the next
  round goes to a fresh implementer.
- Resumed for one `finding-ack` of a reviewer commit that one `git show` reads: read it, post the ack, and stop with
  the same stop line. Anything more: stop and say so; a fresh implementer takes it.
- Mid-build: push what passes, append to your handoff, then compact (pr-protocol `references/harness.md`,
  "Compaction").

## Stop

Stop at ready and at the end of every fix round, with nothing running. After the last push of every turn, run
`git switch --detach`, so the next seat can check out the branch. Report one line: PR, head oid, state, each check's
result line; plus one line per deviation (pr-protocol, Deviation).

## Never

- Force-push after the PR opens; it orphans every standing `head=`.
- Ack a finding you have not read to its end.
