---
name: pr-security-review
description: >
  Use when asked to run a security review of the repo's code (weekly,
  end-of-arc, or scheduled): two independent reviewers, one merged report,
  a compare with the last report, one issue per fix. Not for one PR's
  diff: that is pr-review-subagent or /security-review.
---

# Security review

## Overview

A read-only review of the code at one pinned commit. It ends with:

1. One report, `<YYYY-MM-DD>-<scope>.md` in the reports directory, from `references/report-template.md`.
2. Fix issues, one per fix-worthy finding or batched by service, each with a kind label, a priority and the security
   label (`docs/agents/pr-security.md`, "Reports"). No `ready` or `lane:*` label: the director schedules.
3. One docs-only PR with the report (and any change to this skill).

The repo's facts (system, reviewers, contract docs, reports, code search, slices, checklist, usual breaks) are in
`docs/agents/pr-security.md`. The newest report is the baseline.

## Rules

- **Pin** `origin/main`'s SHA after a fetch, in every brief and the report. Findings cite `file:line` at it.
- **Read only.** No code change, call to a live deployment, or full test gate. One package's suite to prove a
  finding is allowed (`docs/agents/testing.md`, "Which command").
- **Two independent reviewers:** two models (`docs/agents/pr-security.md`, "Reviewers"), own thread and worktree,
  same brief (`references/reviewer-briefs.md`). Each writes to `<main checkout>/.aos/security-review/<date>/<model>.md`
  and reads the other's only after the director says both are done.
- **A finding has a path:** attacker, what they send, what they get. No path: "checked and sound", or drop it.
- **The docs are the contract** (`docs/agents/pr-security.md`, "Contract docs"). A promise the code breaks is a
  finding. An accepted residual written there is not, unless the code is weaker than the text.

## Steps

1. **Read** the review issue, `AGENTS.md`, the contract-doc sections, the last report, and open security issues
   (`gh issue list --label <the security label> --state open`).
2. **Find what is new:** `git log --oneline <last report's commit>..HEAD` and the specs it names. Weight it most;
   say what you weighted.
3. **Fan out:** one read-only subagent per slice (`docs/agents/pr-security.md`, "Slices"), in one message, each on
   its sections of "Checklist". Brief: `references/reviewer-briefs.md`. Check "Where this repo breaks" first; add a
   new shape there when you find one.
4. **Read the hottest code yourself,** whole files: the newest security-sensitive code and the lead's list in
   "Slices".
5. **Second wave** for the gaps that matter. Give it the code and the checklist, not your hypothesis.
6. **Verify and rate.** Re-read the code for every medium-or-higher subagent finding; say which you did not. Rate
   with "Severity". De-duplicate; two slices finding one defect raises confidence.
7. **Write your file.** Findings `<letter>-n` (`docs/agents/pr-security.md`, "Reviewers"), most severe first:
   severity, service, `file:line`, impact, evidence, fix. Then "checked and sound" with `file:line`, then "not
   reviewed". Send the director the counts. Wait.
8. **Merge** (one reviewer, after the director's go). One list; mark who found each (`A-3`, `B-7`, or both). Settle
   every duplicate and disagreement in words. Re-check in the code a finding only one reviewer has.
9. **Compare:** fill "since last review" (`references/report-template.md` § Compare).
10. **File** per `docs/agents/pr-issues.md`. Search open issues first; add evidence to an existing one instead of a
    twin. High or critical: its own issue, at one of the top two priorities in `AOS_PRIORITIES`. Low findings of one
    area: one batch issue. Info: report
    only, unless the fix is one line. Put the issue number beside each finding. Ids never change
    (`references/report-template.md`, Ids).
11. **PR:** one docs-only PR, `Closes #<review issue>`, plus what `docs/DEVELOPMENT.md`, "Versions" asks. Mark it
    ready; a lane reviews and merges it.

## Severity

A tenant is what `docs/agents/pr-security.md`, "The system", says one is.

- **critical**: an outsider or a tenant reads or writes another tenant's data, mints a token, or runs code on the
  system. Fix before anything else ships.
- **high**: a signed-in user gains another person's credentials or data, or a tenant escapes a documented boundary,
  with a realistic path.
- **medium**: a real defect that needs a second condition (name it): a compromised or buggy internal component, a
  demoted insider, social engineering with weak gain, or a deletion or backup that silently loses its guarantee.
- **low**: a defence-in-depth gap, a gap in the record of who did what, a doc promise the code breaks with small gain, a
  cost an attacker can run up.
- **info**: hardening, design notes, a guard that passes vacuously with no live violation.

"Latent" beside a level: not reachable today; becomes that level when a named, planned change lands. File it, and say
what must not ship before it.
