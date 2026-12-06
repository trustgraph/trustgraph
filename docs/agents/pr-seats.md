# Seat policy

This file says how the repo runs its long-running seats: the director, the coordinators, and each seat they start. Each
of them reads it at Setup or Resume. A rule here replaces the skill's default. A section that says "None: skip this
step." keeps the skill's default.

## Compaction

None: skip this step.

## Models and effort

| seat | model | effort |
| :--- | :--- | :--- |
| director, coordinator | `opus` | high |
| designer | `opus` | high |
| implementer | `opus` | medium; high for a security-class PR |
| review owner | `opus` | medium |
| review subagent | `sonnet` | medium; `opus` high for a cold read or a security round |
| merger | `sonnet` | medium |

## Seats at once

At most 3 implementers build at once on this machine: each worktree compiles its own `target/`.
