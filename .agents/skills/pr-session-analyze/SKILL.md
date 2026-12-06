---
name: pr-session-analyze
description: >
  Use when asked to analyze Claude Code session transcripts for this repo:
  the daily fleet digest, token burn by role/skill/tool/subagent, cache hit
  and rebuilds, context size and compactions, idle seats, slow or failing
  commands, docs re-read, or one session's Bash commands. Also on a schedule.
---

# Session Analyze

## Overview

`scripts/analyze_fleet.py` digests every transcript from this repo's checkouts; you add the findings. Deliverable:
`<reports>/analyze/<YYYY-MM-DDTHHMM>.md`, read by pr-skills-improve. Change no other file.

## Before you start

Paths are from this skill's directory. The window starts at the last digest's end:

```sh
../pr-protocol/scripts/aos-reports.py last --kind analyze --field until
```

Exit 1, or a time older than 7 days: use `24h`.

## Daily run

1. Write the digest (Markdown plus JSON beside it; a `WROTE|` line for each):

   ```sh
   scripts/analyze_fleet.py --since <the time, or 24h> --write
   ```

   Exit 1 ("none with a turn in the window"): stop.

2. Read the digest. Read the JSON only through a script.
3. Before you name an outlier's cause, check its session with a per-session script ("Other questions"; 8-character
   id from the digest). Only `usage` sums are real tokens; chars/4 is an estimate.
4. Put `## Findings` just under the `# Fleet digest` title. At most 10 bullets, biggest cost first (weighted tokens,
   or hours):

   ```markdown
   - [<target>] <what the numbers show>. Evidence: <digest section and figure, or the command you ran>. Change: <the
     edit that would help>.
   ```

   `<target>` is a skill, a repo path or a script. Look for:
   - a doc many sessions read whole (Files read most); a command many seats failed (Failing tool calls);
   - a role with low cache hit, many rebuilds or a high peak context. "Compaction points" counts sessions past their
     skill's `aos-compact-at`; many past max means seats ignore notices or the hook is off. "Compactions" splits
     them by starter: harness, seat, or seat hook (`AOS_AUTO_COMPACT`). `compact_payback.py` gives their net cost;
   - cache TTL drift: a group's TTL differs from `AOS_EXPECT_CACHE_TTL`;
   - a role or skill whose weighted tokens grew since the last digest;
   - whole-suite runs by implementers or reviewers (Whole-suite runs) against `docs/agents/testing.md`, "Test
     economy": find the brief or doc line that asked for them;
   - when the digest has a test-broker section (a repo whose test runner is `test-broker`): test runs that fell
     back to this machine, remote hours over target, or long test waits (`test-broker usage --help`).

## Other questions

| Question | Run |
| :--- | :--- |
| Tokens by tool, skill, model or subagent type over dates | `scripts/analyze_transcripts.py --since YYYY-MM-DD --until YYYY-MM-DD` |
| One session's Bash command families by output size | `scripts/analyze_bash_tools.py <session-id>` |
| One session's wall time: model, tools, idle, test runs | `scripts/analyze_wallclock.py <session-id> [--agent <substr>]` |
| A model swap's cost (same tokens, the other model's price) | `scripts/cost_whatif.py price <digest.json> --swap <role>=<model>[:<effort>]` |
| Turns per effort at one PR size | `scripts/cost_whatif.py effort <digest.json>` |
| Cites followed by a whole-file read | `scripts/doc_reads.py <digest.json>` |
| Did compactions cost less than they saved (summary call + cache write after, against smaller reads) | `scripts/compact_payback.py --since <time>` |
| A failing command's real output: each `sed`, `echo "==="` or fleet-script call in one session | `scripts/analyze_{sed,echo,aos}_calls.py <session-id>` |

## Scheduling

The owner sets it. Under T3: `schedule_task` with `{type: "fixed_time", timeOfDay}` and the prompt
`Use the pr-session-analyze skill.`, before the pr-skills-improve run (pr-skills-improve, "Scheduling").

## Then stop

Print the digest's path, and stop. Never edit a skill, doc or issue: that is pr-skills-improve's job.
