# Skills improve: defaults, dispositions, and the log

`docs/agents/pr-improve.md` replaces a default here when its section says more than "None: skip this step."

## Default scope

With no "Scope" in the policy, the improver may change `.agents/skills/` (scripts and tests too), `AGENTS.md`, each
doc a pr-* skill cites (pr-protocol `references/install.md`, "Write the docs the skills cite"), and `.aos-pr-skills.env`.
Anything else is an issue.

## Default hot fixes

With no "Hot fixes" in the policy, a hot fix makes a broken step work again:

1. A command a skill tells an agent to run fails as written.
2. A skill or doc cites a file or heading that does not exist.
3. A fleet script crashes, or prints a line no skill says how to read.

A wording change, a new rule, or a token saving is never a hot fix.

## Dispositions

| disposition | when |
| :--- | :--- |
| hot fix | its kind is a hot fix (above, or the policy), and a session shows it broke |
| improvement | inside the scope, and seen in 2 or more sessions, or one cost the digest ranks in its top five |
| issue | outside the scope, or it needs a design or the owner's choice |
| decline | a one-off, fixed on main already, or a past decline with no new evidence |

Evidence: a digest figure, a session report bullet with its evidence, or a command you ran.

## The log

`$(../pr-protocol/scripts/aos-reports.py dir improve)/<YYYY-MM-DDTHHMM>.md`:

```markdown
---
kind: improve
since: <window start, ISO>
until: <now, ISO>
prs: <numbers>
issues: <numbers>
---

## Read
- <each input, with its count: "12 session reports", "analyze 2026-11-18T06:00">

## Changed
- [<target>] <change> (PR #<n>). Watch: <the figure that should move>.

## Handed off
- [<target>] <to whom, and the PR or issue that holds it>

## Filed
- [<target>] #<n> <why it is not a change here>

## Declined
- [<target>] <why>
```
