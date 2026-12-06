# The report

File: `<YYYY-MM-DD>-<scope>.md` (UTC review day) in the reports directory (`docs/agents/pr-security.md`, "Reports").

## Template

```markdown
# Security review: <scope>, <YYYY-MM-DD>

|                 |                                                                       |
| --------------- | --------------------------------------------------------------------- |
| Date            | <YYYY-MM-DD>                                                          |
| Commit          | `<full sha>` (origin/main)                                            |
| Reviewers       | <Model A> (`<model id>`), <Model B> (`<model id>`); merged by <which> |
| Scope           | <the modules or packages, by name>                                    |
| Weighted        | <what landed since the last review>                                   |
| Method          | <code reading / tests run / live checks>                              |
| Findings        | critical <n> · high <n> · medium <n> · low <n> · info <n>             |
| Previous report | `<file>` or "none (first report)"                                     |
| Review issue    | #<n>                                                                  |

## Summary

<Five lines at most: the state of the system, the top three findings,
what must not ship before a fix.>

## Findings

| Id  | Sev  | Service   | Finding    | Found by | Issue |
| --- | ---- | --------- | ---------- | -------- | ----- |
| S-1 | high | <service> | <one line> | A-2, B-1 | #<n>  |

### S-1 (<severity>) <service>: <title>

- **Found by:** A-2, B-1 (both) | B-7 (<model B> only; re-checked by <who>)
- **Where:** `<file:line>` at the commit above
- **Impact:** <who the attacker is, what they get>
- **Evidence:** <the path in steps, a short quote of the code>
- **Fix:** <the suggested fix>
- **Issue:** #<n>

## Settled between the reviewers

<One line per duplicate that was folded, per severity that differed
(which won, why), and per finding that was dropped after a re-check
(why). An empty section says "none".>

## Checked and sound

<Grouped by checklist topic. Each line: what holds, `file:line`.>

## Not reviewed

<What neither reviewer reached. The next review starts here.>

## Since last review

<See Compare below. First report: "First report: nothing to compare.">
```

## Ids

- A reviewer's file: `<letter>-n` (`docs/agents/pr-security.md`, "Reviewers").
- The merged report: `S-n`, in table order. "Found by" keeps the reviewers' ids.
- An id never changes after the report merges. A later report cites `<date> S-4`.

## Compare ("since last review")

From the previous report's findings table and its issues, write four lists:

- **Fixed**: the issue is closed AND the cited code, re-read at the new commit, no longer has the defect. Name the PR.
- **Still open**: old id, its issue, age in reviews ("open for 3 reviews"). A high still open is the Summary's first
  line.
- **New**: say whether the code is new since the last commit or old code newly found.
- **Regressed**: was "Fixed" or "checked and sound", broken now. Always at least medium.

Then one line `last: c/h/m/l/i → now: c/h/m/l/i`, and one line for the last report's "not reviewed" items this one
covered. Never copy an old finding forward without re-reading the code; list one neither fixed nor confirmed as
"not re-checked", by id.
