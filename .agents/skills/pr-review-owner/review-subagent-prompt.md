# Review Subagent Prompt Template

Three blocks. Placeholders in [CAPS]. Contents: Dispatch — round 1 · Cold read — the last round · Resume — every
round after the first.

Before round 1:

1. Generate [BRIEF_FILE] and [DIFF_FILE] (pr-review-owner, Stage 2 step 1).
2. Generate [ISSUE_FILE] with `../pr-protocol/scripts/issue-brief.sh <n>` (`<n>` = the PR's `Closes #N`). Fix rounds
   reuse it.
3. Make [REVIEWER_WORKTREE]: a detached tree `rev-<pr>-r<n>` at [HEAD_SHA] (`docs/DEVELOPMENT.md`, "Worktrees").
4. Fill [SKILL_FILE] with this machine's pr-review-subagent SKILL.md path.

## Dispatch — round 1

```
Dispatch with the harness's agent tool:
  description: "Review PR [N] round [R]"
  model: [MODEL — REQUIRED; an omitted model silently inherits the session's]
  effort: [EFFORT — REQUIRED: docs/agents/pr-seats.md, "Models and effort"]
  prompt: |
    You are pr-review-subagent. Read your skill first and follow it:
    [SKILL_FILE]. One round, then return.

    BIND YOUR WORKTREE FIRST: `cd [REVIEWER_WORKTREE] && git fetch -q origin
    +pull/[N]/head && git checkout -q --detach [HEAD_SHA] && git rev-parse
    HEAD`. A mismatch is a stop.

    PR: [N]   Head: [HEAD_SHA]   Tier: [docs|code]   Round: [R]
    Scope: [FILES OR DIMENSION]
    Brief: [BRIEF_FILE]          ← the PR body and file list
    Issue: [ISSUE_FILE]          ← the closed issue's body and comments, your population
    Diff:  [DIFF_FILE]           ← commits + stat + full diff, your view of the change

    Scratch: a scratchpad subdirectory named after your agent id
    (`docs/agents/testing.md`, "Scratchpad").

    Read the diff file once; its context lines ARE the changed files. Do not
    re-pull it or crawl the codebase. Look outside it only for a concrete
    named risk (API contract, shared state, lock order): one check per risk,
    named in your report.

    Fix the trivial class in-round (your Minor fixes section). Mutation runs
    through the mutation tool (`docs/agents/testing.md`, "Coverage").

    Do not post to the PR: return your findings (your Return format); I post
    the verdict. Before you return, remove your tree (your skill, "Remove
    your tree"). Then stay available: I resume you for the fix round.
```

## Cold read — the last round, when the prescope names one

A fresh dispatch, never a resume. [DIFF_FILE] from `review-package.sh <pr>` (no `--since`) at the last fix round's
head; round-1 [ISSUE_FILE]; its own detached tree `rev-<pr>-cold` at [HEAD_SHA].

```
Dispatch with the harness's agent tool:
  description: "Cold read PR [N]"
  model: [MODEL — REQUIRED; an omitted model silently inherits the session's]
  effort: [EFFORT — REQUIRED: docs/agents/pr-seats.md, "Models and effort"]
  prompt: |
    You are pr-review-subagent. Read your skill first and follow it:
    [SKILL_FILE]. One round, then return.

    BIND YOUR WORKTREE FIRST: `cd [REVIEWER_WORKTREE] && git fetch -q origin
    +pull/[N]/head && git checkout -q --detach [HEAD_SHA] && git rev-parse
    HEAD`. A mismatch is a stop.

    PR: [N]   Head: [HEAD_SHA]   Tier: code   Round: cold read
    Scope: the whole PR
    Brief: [BRIEF_FILE]   Issue: [ISSUE_FILE]   Diff: [DIFF_FILE]

    Cold read. Do not read the PR thread, earlier verdicts or findings.
    Judge correctness, simplicity and elegance as if no one had reviewed it.

    Scratch: a scratchpad subdirectory named after your agent id
    (`docs/agents/testing.md`, "Scratchpad"). Mutation runs through the
    mutation tool (`docs/agents/testing.md`, "Coverage").

    Read-only: commit nothing; return a trivial defect as a NON-BLOCKING
    finding. Do not post to the PR. Before you return, remove your tree
    (your skill, "Remove your tree"). Then stay available: I resume you to
    read the fix of a BLOCKS.
```

## Resume — every round after the first

Resume the id the dispatch returned; never dispatch again (exceptions: pr-review-owner Stage 2 step 3's fresh reader,
and Cold read). Reply handling: pr-review-owner, Stage 2 step 3.

```
Resume the existing agent:
  to: [AGENT_ID from the round-1 dispatch, or the cold-read dispatch for a fix of its BLOCKS]
  summary: "PR [N] round [R]: judge the fix at [HEAD_SHA]"
  message: |
    Round [R] on PR [N]. New head [HEAD_SHA].

    MOVE YOUR WORKTREE FIRST: `cd <your worktree> && git fetch -q origin
    +pull/[N]/head && git checkout -q --detach [HEAD_SHA] && git rev-parse
    HEAD`. Tree gone: make it again at [HEAD_SHA]. A mismatch is a stop.
    Remove the tree again before you return.

    Package: [DIFF_FILE]  ← the FIX only, [LAST_REVIEWED_HEAD]..[HEAD_SHA].
    Fix-round scope rules: your skill.

    The implementer's answer: [REPORT_OR_ACK_SUMMARY]. Unverified claims;
    check them against the package. A stated rationale never downgrades a
    finding.

    If this package contains a commit YOU pushed, say so and return without
    judging it.

    One round, then return to me and stay available.
```
