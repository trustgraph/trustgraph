# Cold read

The review owner runs it (Stages 2 and 3). The coordinator reads "The bar" to brief an owner.

## The bar

The cold read is one more round after the last fix round, before signoff. The `Review depth:` line says whether a PR
gets one (`docs/agents/pr-review.md`, "Review depth"). With no word in the line, a code PR at or above the bar gets
one.

Bar: a new verb, config key or frontmatter key; a new subsystem or engine; a security or confinement change; or ~300
changed source lines (tests and docs excluded).

## The round

1. Dispatch a FRESH pr-review-subagent with the Cold read block: whole PR (`review-package.sh <pr>`), brief, issue,
   no thread.
2. Post its verdict per Stage 2, steps 4 and 5.
3. A BLOCKS gets a fix round with its own `round-start`, read by the cold reader on a resume.
4. Each NON-BLOCKING finding: a fix round or a follow-up, your choice.
