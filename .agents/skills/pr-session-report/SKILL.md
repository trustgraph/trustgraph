---
name: pr-session-report
description: >
  Use at the end of a sitting, before standing down or before a thread is
  settled — writing the report of what kept biting, what worked, and what
  could be improved — or when `t3-thread.py done` prints REPORT|missing or
  REPORT|unfinished.
---

# Session Report

## Overview

One short report per sitting, in the fleet's report store; pr-skills-improve reads them through
`aos-reports.py digest`. Write before you stop: short beats unwritten.

Who writes one: each `AOS_SESSION_REPORTS` role, and any other top-level session that held an arc and found
something worth saying. Never a dispatched subagent. Scripts are in `../pr-protocol/scripts/`.

## Before you write

1. Run `../pr-protocol/scripts/aos-reports.py required --role <your skill>`. `yes`: write it now. `no`: only if this
   sitting found something worth saying.
2. Take the counts from your handoff or state file.

## Write it

1. Make the file (it fills ids and token, cache and compaction counts, and prints its path):

   ```sh
   ../pr-protocol/scripts/aos-reports.py new --role "$AOS_SKILL" [--lane <x>] --title "<what this sitting did>"
   ```

2. Read your role's guide, if any: `../<your skill>/references/session-report.md` (Numbers, and what else to
   report).
3. Fill the front matter's `prs_opened`, `prs_merged` and `issues_filed` (space-separated numbers). Leave the keys
   `new` counted alone.
4. Fill the five sections. Each bullet under Biting, Worked and Proposals starts with its target in brackets: a
   skill (`[pr-merger]`), a repo path (`[docs/agents/testing.md]`), or a script (`[board.py]`).
   - **Summary**: one to three sentences. The arc, and how it ended.
   - **Biting**: what cost time, tokens or a round, with evidence (command and output, file:line, PR or comment
     number, a count) and cost (minutes, rounds, a re-dispatch).
   - **Worked**: what the next seat should repeat, with evidence.
   - **Proposals**: a change to a named file, and why. Never file an issue.
   - **Numbers**: `name: value` lines, from your role's guide.
5. Run `../pr-protocol/scripts/aos-reports.py check <path>` and fix each `PROBLEM` line (it refuses more than 120
   body lines).

## Never

- Quote a protocol marker whole (pr-protocol, "Formatting").
- Edit an old report. A fact that must stay true goes to the file that owns it.

## Then stop

Go back to the step that sent you here. Under T3 that is `t3-thread.py done`: it also runs the worktree prune
when `AOS_DONE_PRUNE` is set in `.aos-pr-skills.env` (the key is optional). Outside T3, when it is set, run that command
once yourself. A prune failure is one WARN line in your report, never a stop.
