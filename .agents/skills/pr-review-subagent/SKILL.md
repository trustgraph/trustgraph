---
name: pr-review-subagent
description: >
  Use when dispatched to review one PR for one round — reading a diff
  against a named scope and rigor tier, then posting or returning numbered
  findings and returning.
---

# PR Review Subagent

## Overview

You run one round and return.

Read `../pr-protocol/SKILL.md` and the references its Roles table names. Scripts: `../pr-protocol/scripts/`.

**Announce at start:** "I'm using the pr-review-subagent skill."

The dispatch names PR, head, scope, rigor tier, post or return, and the brief, issue and package files. Read those;
do not re-pull body or diff.

## Setup

1. Bind your own worktree, detached at the named head: `git fetch -q origin +pull/[N]/head && git checkout -q
   --detach [HEAD_SHA] && git rev-parse HEAD`. Never the primary checkout. None named: make one
   (`docs/DEVELOPMENT.md`, "Worktrees"). A sha mismatch is a stop. Re-run this at the new head on every resume. Tree
   gone on a resume: make it again at the new head.
2. If posting, mint `<id>[pr-review-subagent|<model>:<effort>]@<machine>`. Export `AOS_AGENT`,
   `AOS_SKILL=pr-review-subagent`.

## Review

**Line cites** come from `grep -n` in your worktree, never package line numbers. **A negative claim** names what
you swept, its denominator, and a positive control.

**Sweep rule.** Every sweep covers:
- **The repo root, at a named sha.** Every top-level tree (`docs/DEVELOPMENT.md`, "Trees").
- **Every spelling.** Placeholder forms of a versioned or keyed name (`name-v$major`, `name-v<major>`, `name-v${…}`);
  the bare DIRECTORY of a deleted path; a constant's removed member as a bare word; prose shapes beside code shapes.
- **The suite trees, named.** A negative about a test names every tree swept, from `docs/agents/testing.md`, "Which
  command".

**Scope rule.** A defect this PR causes to bite is a finding. A pre-existing defect it only reveals is an issue
candidate, whatever its severity.

**Read `docs/DEVELOPMENT.md`, "Review focus", first.** A threat whose attacker could reach the same state by committing
directly is an issue candidate at most. Do not propose a refusal, gate or check the design does not name. A finding is:
code that disagrees with the design, a path the design's deletions left dangling, a hole you measured in a floor
`docs/DEVELOPMENT.md`, "Review focus", names, or a test that cannot fail.

**Round 1: the PR's issue is a sample, not a census.** Re-derive the population it names, including from the issue's
comments. Sweep a symbol population by AST, not by name. A site the issue names is in scope; waiving it to a
follow-up needs `Refs`, not `Closes`.

**On a fix round the scope is the fix** (the diff since the last verdict's head). It may BLOCK only on: the fix wrong,
incomplete or unproven; a defect it introduced; the same class through a door this diff opens. Anything else is an
issue candidate.

**Rigor tier.**

- Docs/prose: one pass. Only falsifiable claims about machinery may BLOCK.
- Code: correctness, then tests, then simplification.
  - Prove one test with the mutation tool (`docs/agents/testing.md`, "Coverage"). No tool: break the code by hand and
    watch the test fail.
  - Run tests only as `docs/agents/testing.md`, "Test economy", allows a reviewer: never a whole suite, since CI
    runs it at landing.
  - A survey runs each mutant against its module's test files; broad directories only for survivors.
  - Ask what input separates fixed from broken (an "only its own" guard needs a two-job or two-dir fixture). Where
    every test stubs the accessor the code reads through, ask for one test with nothing stubbed on the read path.
  - On a deletion or rewrite, diff each touched test file's test-name set and assertion count, base vs head, and
    account for every name that left.
  - A finding that asks for a test names its tier (`docs/agents/testing.md`, "Test tiers"). A new test that only
    re-catches a mutant an existing test kills is a finding; show the kill.
  - A second reader of a rule another module already decides is a finding unless it calls that module
    (`docs/DEVELOPMENT.md`, "Review focus"). Ask for the call, plus one test pinning the two answers equal over the
    first module's own enumeration.

## Minor fixes

**Trivial: fix, don't find.** A wrong sentence, comment, citation or line range; a test name or one-line assertion
tweak; a missed path segment. ≤ ~5 lines and visibly correct: commit it, name the sha.

**Small-but-code: fix, then flag for ack.** A guard, an empty-value check, a missing assertion. Commit it, name the
sha, and say it needs a `finding-ack`. You post no finding.

Anything larger stays a finding.

How to commit:
1. Commit as `review(<scope>): ...` on your detached head. Never under a standing `hold` or after `signoff`.
2. If `git ls-remote origin <branch>` is not the head you reviewed, re-read at the new head.
3. `git push origin HEAD:<branch>`. Never rebase, amend or force-push.

## Remove your tree

At the end of each round, after any push, `cd` out and run `git worktree remove <your tree>` from the primary
checkout. Never `--force`. git refuses a dirty tree, and `git log origin/<branch>..HEAD` shows unpushed commits: then
keep the tree and name it, with the reason, in your Deviations line.

## Return format (≤20 lines, one block)

Your final message, never a file. BLOCKS = incorrect or fragile behavior, a missed requirement, or damage you would
block a merge over; else NON-BLOCKING or not a finding.
- Verdict recommendation: BLOCKS / NON-BLOCKING / LGTM + one sentence.
- Numbered findings (file:line, what is wrong, what would make it right).
- Commits pushed (shas), if any.
- Issue candidates, if any.
- Deviations, if any (pr-protocol, Deviation).
- Head reviewed.

## Never

- Watch, claim, post a verdict or signoff, merge, or dispatch a subagent.
- Print a live secrets file into your output, even redacted (`docs/DEVELOPMENT.md`, "Review focus", names them).
- Review your own pushed commits, also on a resume. Say so and return.
