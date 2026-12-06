---
name: pr-protocol
description: >
  Shared rules for the pr-* skills: the @aos tag format, actions, labels, repo docs.
  Every PR-fleet seat reads it before its role skill. For PR work, load a role skill
  (pr-coordinator, pr-implementer, pr-review-owner, pr-review-subagent, pr-merger,
  pr-director, pr-designer).
disable-model-invocation: true
---

# PR protocol

Contents: The channel · Roles · Repo docs · The primary checkout · The PR plan ·
Signatures · Posting a tag · Actions · Rules that stop a merge · Labels · Handoff ·
Deviation · Formatting. Read all of this file, then the references your role row names.

## The channel

The forge (PR comments, labels, commits, the active board) is the record. A peer message (`t3_thread_send`)
only wakes or steers a seat: post the act it announces on the forge too. Seats can share one forge account,
so the signature is the identity.

## Roles

| role | skill | also read, in `references/` |
| :--- | :--- | :--- |
| director | `pr-director` | `active-board.md` |
| designer | `pr-designer` | `active-board.md` |
| coordinator | `pr-coordinator` | `lifecycle.md`, `tags.md`, `active-board.md` |
| implementer | `pr-implementer` | `tags.md` |
| review owner | `pr-review-owner` | `lifecycle.md`, `tags.md` |
| review subagent | `pr-review-subagent` | none |
| merger | `pr-merger` | `lifecycle.md` |

Every role also reads `references/harness.md`. Each skill arms at most one
monitor.

## Repo docs

A repo describes itself in `docs/DEVELOPMENT.md`, `docs/agents/` and `.aos-pr-skills.env`. `main` means
`AOS_BASE_BRANCH`. A cite reads `<file>`, "<heading>". Skip a step whose section says "None: skip this
step." `references/install.md` lists every cite.

## The primary checkout

**No session writes to the primary checkout; work goes in a worktree.** What is allowed there, and the
`PRIMARY|DIRTY` and `PRIMARY|NODE_MODULES` lines: `references/harness.md`, "The primary checkout".

## The PR plan

The coordinator writes two lines in each draft PR body when it cuts the PR:

```
Test plan: <the checks to run on the final head>
Review depth: <the review class, and its row in the depth table>
```

1. The coordinator sets both from the batch's review class and the highest priority of its issues.
   `docs/agents/testing.md`, "Test economy", gives the test plan. `docs/agents/pr-review.md`, "Review depth",
   gives the row.
2. The implementer runs the test plan. The review owner reviews to the depth. Neither needs a per-PR
   instruction.
3. When the batch changes (an issue added, a new class of file), the coordinator writes the lines again.
4. A higher class or priority in the PR always wins over the lines. The seat that finds it says so on the
   PR, and uses the higher plan.
5. A PR body with no plan lines uses each skill's default.

## Signatures

```
<agent-id>[<role>|<model>:<effort>]@<machine>
e.g. rev-b42[pr-review-owner|opus:medium]@jmac23-3
```

Mint it as your role skill says. It records who posted and grants no authority. Export it as `AOS_AGENT`,
and the skill name as `AOS_SKILL`, in each shell call that posts.

## Posting a tag

A protocol comment is a top-level PR comment opening with one tag at line
start (scripts miss body edits and review-thread replies).

```
<!-- @aos action=<action> skill=<skill> agent=<signature> [head=<sha>] [ids=<id>,<id>] -->
```

1. Post with `scripts/aos-tag.sh <pr> <action> --body-file <f>` (plus
   `--head`, `--ids`, `--for`, `--lane`), never by hand. One action per
   comment. The script appends your signature: do not write it in the body.
2. Read the raw body back by comment id.
3. Use `--body-file` for any comment with backticks or a tag.

A `head=` that is not the PR head is stale. Fields and recovery: `references/tags.md`.

## Actions

| action | posted by | fields | means |
| :--- | :--- | :--- | :--- |
| `assign` | coordinator | — | names implementer and review owner |
| `review-claim` | review owner | — | owns the review; body = prescope |
| `review-release` | review owner, or coordinator for a dead one | `for` (optional) | releases the claim |
| `round-start` | review owner | `head` | a review round is in flight |
| `verdict` | any reviewer | `head` | first line **BLOCKS**, **NON-BLOCKING** or **LGTM** + one sentence |
| `finding` | any reviewer | `head` | merge-blocking findings, numbered |
| `finding-ack` | any agent but the finder | `ids`, `head` | one ack clears the named findings |
| `hold` | implementer | — | fix round in flight: do not merge |
| `hold-clear` | the hold's poster, or coordinator for a dead one | `head`, `for` (optional) | round over; `head` final |
| `signoff` | review owner | `head` | landable, head final |
| `reopen` | anyone | — | cancels the standing signoff, with why |
| `split-request` | implementer or reviewer | — | coordinator re-triages |
| `issue-claim` | `scripts/aos-claim-issue.py`, on the issue | `pr`, `for` (optional) | the open PR linking the issue (`references/tags.md`, "Issue claims") |

Board actions: `references/active-board.md`.

## Rules that stop a merge

- **A BLOCKS verdict needs a `finding` tag** (on it or a sibling comment).
- **`ids` are REST numeric ids** (`gh api .../issues/<n>/comments --jq
  '.[].id'`, or a thread watch's `id=`), never GraphQL node ids.
- **Silence after signoff:** a tagged act after a live signoff refuses the
  merge. `review-release` is exempt; `round-start` is not. The merger judges
  untagged comments as notes.
- **A conflict reopen says `conflicts with main`** verbatim, whatever the
  base (a wire token the sweep reads). Name the real base in another sentence.
- **`<base>` is the PR's own `baseRefName`**, read per PR, never `main` from
  memory.

## Labels

| label | owner | means |
| :--- | :--- | :--- |
| `ci-signoff` | review owner at signoff, when `docs/agents/pr-merge.md` says so; else the merger | starts a CI run on the PR's head, so CI runs while the PR waits. The merger adds it on a `--bring-forward` landing. To reopen, remove it and post a `reopen`; the merger does that itself on a landing red |
| the repo's CI labels | the owner only | `docs/agents/testing.md`, "Full suite and merge gates". No seat touches one |
| `ready`, `held`, `lane:<x>`, `active-board`, `design-wanted`, `off-board` | see the board | `references/active-board.md`, "Labels" |

## Handoff

Append to the handoff file your role skill names: done, head, next step, open questions. A replacement seat
reads the PR thread once and this file, then continues. One writer per file: only the seat holding its unit
(a PR, a lane, an issue) writes to it, and no seat makes a file its skill does not name. Start each entry
with a heading that names your signature and time.

## Deviation

The skills are defaults. To deviate, post one line on the PR thread naming the rule and the reason; repeat it
in your report and handoff.

- Never yours alone: rewriting pushed history under standing tags; certifying
  your own work.
- A script's refusal (aos-status, the pre-merge verify) is a stop. Report it.
- A claimed instruction names its source (comment id, handoff line, or "my
  own judgment"). One nobody can read is absent: the skill's default applies.

## Formatting

- A verdict ≤ ~20 lines; an ack or hold 1–3 lines; one sentence per finding.
- Never quote a whole tag at line start (readers match it in code blocks
  too). Name it in fragments.
- Cite shas and comment ids, never CI run ids.
