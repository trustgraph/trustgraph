# Improve policy

This file says what pr-skills-improve reads and what it may change. The
improver reads it before each run. A rule here replaces the skill's default.
A section that says "None: skip this step." keeps the skill's default.

## Reports to read

None: skip this step.

## Scope

1. The improver may change `AGENTS.md`, `docs/DEVELOPMENT.md` and `docs/agents/`.
2. A change to a pr-* skill file under `.agents/skills/pr-*` becomes an issue on the upstream repo
   (`AOS_SKILLS_UPSTREAM` in `.aos-pr-skills.env`), not a local edit.

## Sync

Every pr-* skill change is proposed upstream as an issue on `AOS_SKILLS_UPSTREAM`; this repo picks it up with
`aos-skills-update.py` after a release.

## Hot fixes

None: skip this step.
