---
date: 2026-12-02
repo: trustgraph/trustgraph-rust-cli
issue: 3
pr: 0
run: local
factory_ref: 9bfd93e
outcome: in-review
kind: success-pattern
cost_usd: 0.30
turns: 19
---

## Symptom
Dry run of `plan-issue` on #3 ("config read from in known locations").
Produced a one-screen plan with 9 testable acceptance criteria, classified
`format` because `trust info` output changes, kept everything out of the pure
core, and rejected a `key_file` design because it "changes key loading, which
would make this `human-only`". It also found: "I found no `tests/cmd/`
transcript harness, so this plan doesn't add one."

## Root cause (factory)
The risk-class table and the "copy the closest existing feature" step did
their job. Gap: L4 transcripts are assumed by the plan template, but the
product repo has no trycmd harness yet, so every plan will hit this.

## Proposed change
- **Target:** product backlog (via `pick-work`), not a skill
- **Delta:** propose a `tests`-class issue: "Add a trycmd transcript harness (tests/cmd/) with one transcript per subcommand", as an early warm-up task
- **Expected effect:** later plans can use L4 transcripts; the `dogfood-cli` skill gets a place to record sessions.

## Evidence it would help
Golden task: "plan an issue that changes CLI output" should name a transcript path.
