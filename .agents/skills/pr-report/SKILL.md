---
name: pr-report
description: >
  Use when the owner asks for a PR report, a progress or activity report, a dashboard, or a weekly summary of
  the fleet's work: PRs opened, merged and closed, issues filed and closed, time to merge, tokens and cost per
  PR, over the last 7 days or another window. Also for a scheduled task that asks for one.
---

# PR Report

## Overview

One script writes one HTML page: number cards, charts per day, a summary, and a table of PRs, for a time window.
The page has a day picker and a picker for past reports. You run the script and give the owner the link.

The script is `scripts/pr-report.py`. It reads `gh` and this machine's Claude Code transcripts. It changes
nothing on the forge. The store is `<AOS_REPORTS_DIR>/pr-reports/` (default `.aos/reports/pr-reports/`),
machine-local and gitignored.

**Announce at start:** "I'm using the pr-report skill."

## 1. Is anyone there to ask?

Ask the owner a question only when a person sent the request in this chat. A scheduled task's prompt, or a
prompt that says scheduled, automated, cron or unattended, has no one to answer. Then never ask: follow the
**Unattended** rules below. When you are not sure, treat the run as unattended.

## 2. Pick the window

1. When the request names a window, use it, and do not ask. Windows are whole days and end at today's midnight,
   so the numbers are final. Map the request:
   - "last 7 days", "last week", "weekly": `--since 7d` (the 7 full days before today). "last 30 days": `30d`.
     "yesterday": `1d`.
   - "today", "so far today": `--since 1d --include-today`. "this week so far", "including today": add
     `--include-today` to the window (today is a partial last column).
   - "last 24 hours", "last 48 hours": `--since 24h`, `48h` (the whole hours before the current one).
   - "since Monday", "since Dec 1": that date, as `YYYY-MM-DD`.
   - "since the last report": `last`.
   - An end date ("for the week up to Friday"): add `--until YYYY-MM-DD` (the end of that day).

   The page groups a window of 72 hours or less by hour, one over 45 days by week, and the rest by day.
2. Else run `scripts/pr-report.py plan`. It prints:

   | line | means |
   | :--- | :--- |
   | `REPORTS\|<n>\|<dir>` | how many reports exist, and where |
   | `LAST\|<id>\|<since>\|<until>\|<hours>` | the newest report, and the hours since its window ended |
   | `DEFAULT\|<since>\|<why>` | the window an unattended run uses |
   | `REPLACE\|<id>\|<why>` | a report inside the last 7 days (a mid-week run), or one with the same window |

   - **Unattended:** use `DEFAULT`. Never replace a report.
   - **A person is there,** and the plan shows a `LAST` or a `REPLACE` line: ask one question. Offer, in this
     order: the `DEFAULT` window; the 7 days before today, replacing each `REPLACE` report; another window. When
     there is no report yet, do not ask: use `7d`.

## 3. Generate

```sh
scripts/pr-report.py generate --since <since> [--until <date>] [--include-today] [--replace <id>]...
```

- Add `--replace <id>` only when the owner said yes to it, or asked for it in words ("replace the mid-week
  report"). It removes that report after the new one is written.
- It takes from seconds (24 hours) to three minutes (30 days) on a busy repo: it reads every transcript and PR of
  the window and the window before it. Give the command a 10-minute timeout. Do not run two at once.
- Exit 1: a refusal (an unknown `--replace` id, a bad window). Read stderr, fix the argument, run once more.
- Exit 2: a read failed (`gh` or `git`). Say so, with the stderr line. Do not retry in a loop.

## 4. Report back

The script prints `REPORT|<path>` and `NUMBERS|<key=value ...>`, then a `REPLACED|<id>` line for each report it
removed.

1. Give the owner the HTML path as a link they can open (an absolute path). `index.html` in the same folder is
   always the newest report.
2. Add three to five short lines from `NUMBERS`: PRs merged and closed without merge, issues filed, closed and
   open, the median time to merge, the tokens and the estimated cost. Say that the tokens and the cost are Claude
   Code's on one machine (`machine=`) only.
3. Say which report you replaced, if any.

Do not open the page in a browser unless asked. Do not paste the JSON.

## What the numbers mean

- **Each report compares** with the window of the same length just before it. A picked hour, day or week
  compares with the average per column of the window.
- **Tokens** are Claude Code's on this machine only: no other machine, no other agent. The page names the
  machine (the short host name; `--machine <name>` sets another). They are input, output, cache writes and cache
  reads. Cost is list price per model (pr-session-analyze `scripts/cost_whatif.py`).
- **Incomplete tokens:** Claude Code deletes a transcript `cleanupPeriodDays` after its last write (its
  `settings.json`; default 30). When a window, or the window before it, starts earlier, the page says so and
  hides the token and cost changes. Say so when you report a long window.
- **Tokens per PR**: a message links to a PR by its branch, then a number in its branch, worktree or title (a PR
  number, or an issue a PR closes). With `COMMAND_LINKING` (top of `scripts/pr-report.py`, on by default), it then
  links by the PR the session's commands named last, and a subagent by its parent's PR. Coordinator sessions stay
  fleet overhead. The summary gives the split: linked, overhead, not linked. `TIME|` shows what each phase cost.
- **Review rounds**: the `action=round-start` comments on the PR (pr-review-owner `SKILL.md`, "Per round").
- **Open issues per column** are counted back from today's total. A reopened issue is not counted.
- **Waits on you**: open issues with an `AOS_PARKED` label.
