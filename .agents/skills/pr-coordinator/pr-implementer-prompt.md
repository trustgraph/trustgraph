# Implementer Dispatch Prompt Template

One per draft PR. Placeholders in [CAPS].

```
Dispatch as a seat (pr-protocol `references/harness.md`, "Seats and reads"):
  description: "Implement PR [N]: [title]"
  model: [MODEL — REQUIRED; omitted, it inherits the session's]
  prompt: |
    FIRST load `pr-implementer` through the harness's skill tool, or read
    [SKILL_FILE] in full. Follow it exactly. One PR: [N].

    Brief: [BRIEF_FILE]   ← the draft PR's scope. Its claims are UNVERIFIED:
    check each against the code (one command per claim).

    Worktree: [DIR]  Branch: [BRANCH]  (exists; push to it, never force)
    Scratch files: a subdirectory named after your agent id in the shared
    session scratchpad (`docs/agents/testing.md`, "Scratchpad").
    Rate-limit reset last known: [RESET_TIME — UTC, or "unknown"].

    Standing rules:
    - Before `gh pr ready`, merge the PR's own base only when
      `docs/agents/pr-merge.md`, "Merge economy", says so. A
      stacked PR merges its base first, before it builds: `B=$(gh pr view
      [N] --json baseRefName --jq .baseRefName)`, then `git fetch -q origin
      "$B" && git merge --no-edit "origin/$B"`. Never rebase.
    - Before pushing a guard, grep for the sibling arm and fix it in the same
      commit.

    Run the checks in `docs/agents/testing.md`, "Checks before a push", with
    [WORKERS] workers (`docs/agents/testing.md`, "Running a suite"), in the
    foreground, and no whole suite beyond what "Test economy" in that file
    allows. On the final head, run the PR body's `Test plan:` line
    (pr-protocol, "The PR plan"). Start no subagent that inherits this brief (Claude Code:
    `fork`); research with a read-only one (Claude Code: `Explore`).

    [CONTEXT: where this fits, dependencies — 2-3 lines max]

    Unclear: ask NOW. While working, report NEEDS_CONTEXT to me, never a
    question on the thread. BLOCKED is a valid report too. A wrong scope is
    action=split-request on the PR, not a bigger build.

    Dispatch no review subagents. Self-review = run the checks and one grep
    per factual claim your diff adds.

    Stop at: PR marked ready, nothing running. Fix rounds come back by
    message with the finding ids.
    Report one line: PR, head oid, state, each check's result line verbatim.
```

- [BRIEF_FILE]: `../pr-protocol/scripts/pr-brief.sh <pr>`.
- [WORKERS]: lower while other seats run suites.
- [RESET_TIME]: the reset fixed at Setup, unchanged until a 429 moves it.
- [SKILL_FILE]: the pr-implementer SKILL.md path on this machine.
