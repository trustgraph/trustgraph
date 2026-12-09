# Issue tracker

Issues live on GitHub: `gh issue list`, `gh issue view <n>`, `gh issue create`. An issue states the problem, the
expected result, and how to check it. Link the PR with `Closes #<n>` in the PR body.

## Labels

| set (`.aos-pr-skills.env`) | labels | meaning |
| :--- | :--- | :--- |
| `AOS_PRIORITIES` | `P0`, `P1`, `P2` | now, soon, later |
| `AOS_KINDS` | `bug`, `enhancement`, `chore`, `documentation` | the kind of change |
| `AOS_PARKED` | `owner-action`, `blocked` | never scheduled: waits on the owner, or on something outside the repo |
| `AOS_UNSCHEDULED` | `question` | not scheduled; still reported when it has no priority |
| `AOS_NOT_AREA` | `duplicate`, `invalid`, `wontfix`, `question`, and the board labels | never an area |
| areas | `area:core`, `area:cli`, `area:bindings`, `area:docs`, `area:release` | the part of the repo an issue touches; lanes own areas |

Board labels (`ready`, `held`, `design-wanted`, `active-board`, `off-board`, `ci-signoff`): the pr-protocol skill.

## The issue skills

None: skip this step.

## Backlog files

- `docs/factory/trust-ecosystem/backlog.md`: 12 issue drafts for standards work, in standards-map order. Its
  status table says which have shipped; still open: 3, 8, 11, 12, and the remainders of 1, 2 and 9.
- `docs/plan/README.md`: the roadmap's phases and open items.

Promote an item to an issue when it is scheduled; then mark it filed in the backlog file.
