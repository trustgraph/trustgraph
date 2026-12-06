# Two reviewers, and the slices

## The two reviewers

The director launches two threads at one commit, one per model, each in its own worktree, with this brief:

> You are the <MODEL> reviewer for issue #<n>. Review <scope> at
> origin/main `<sha>` (pin it). Follow the `pr-security-review` skill.
> Weight <what landed since the last report>. Write your findings to
> `<main checkout>/.aos/security-review/<date>/<model>.md` (outside git).
> Do NOT read the other reviewer's file until I say both are done. No
> code changes; never call a live deployment. Then send me
> "<MODEL> PHASE 1 DONE: <n> findings (c/h/m/l)" and wait.

The reviewer the issue names merges after the director's GO. The other answers questions about its own findings and
reads the draft report once.

## Slices (one subagent each, read-only, one message)

Every brief starts with:

> You review one slice of a security review (issue #<n>) of <the
> system, in the words of `docs/agents/pr-security.md`, "The system">.
> Work in the current directory (commit `<sha>`). Do not change branch,
> edit a file, call a live deployment, run tests, start subagents,
> or read `.aos/security-review/`. Read first: `AGENTS.md`, the named
> contract-doc sections, the named specs. Code search: <the line from
> `docs/agents/pr-security.md`, "Code search">. Every finding needs a
> concrete path (who, what they send, what they get) and code you read
> end to end; drop or mark "unconfirmed" the rest. An accepted residual
> in the contract docs is not a finding unless the code is weaker; a doc
> promise the code breaks is one. Return at most 1200 words: findings
> (title, severity, service, file:line, path, short evidence, fix,
> confidence), then "checked and sound" with file:line, then what you did
> not reach.

Then the slice and its checklist sections (`docs/agents/pr-security.md`, "Slices" and "Checklist").

## Cost

`docs/agents/pr-security.md`, "Reviewers". A weekly review can drop each slice whose code did not change
(`git log <last sha>..HEAD -- <paths>` is empty) and re-check only its open findings.
