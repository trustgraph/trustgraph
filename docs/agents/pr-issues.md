# Issue policy

This file says who files issues, how a director supersedes them, and which issues go in one PR. The director reads it
at "Scheduling", and the coordinator at Stage 1. A rule here replaces the skill's default. A section that says
"None: skip this step." keeps the skill's default.

## Who files

1. The owner files issues, and so may the director and any seat. A seat that finds out-of-scope work files it with a
   kind, a priority and an area label, and does not schedule it.
2. A seat that files while a director is live tells the director in one `t3_thread_send` line with the issue number.
3. Issues opened before the monorepo (#9 to #44) describe the 2016–2022 protocol. The director triages each one
   before scheduling: close it as superseded with a one-line reason, or rewrite it for `next`.

## Superseding issues

None: skip this step.

## Batching and PR cuts

1. One PR per issue by default. Batch small issues in one area into one PR when they touch the same files.
2. Target under 400 changed lines (excluding lock files and golden files). Cut larger work into a stack of PRs, each
   one green on its own.
3. Docs-only work never shares a PR with code, so it can land as is.

## Parent issues

None: skip this step.
