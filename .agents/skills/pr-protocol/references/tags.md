# Tags: fields, matching and recovery

Contents: Fields · How readers match a tag · Claims and holds · Issue claims · Rounds · Reopens · Examples. The
action table and the rules that stop a merge are in `SKILL.md`.

## Fields

- `action`: one per comment.
- `skill`: the skill that wrote it (a coordinator releasing a dead reviewer posts from its own skill).
- `agent`: the full signature.
- `head`: on `verdict`, `finding`, `finding-ack`, `hold-clear`, `signoff`, `round-start`. A `head` that is not the PR
  head is stale.
- `ids`: `finding-ack` only. REST numeric comment or review ids, comma-joined, never list positions.
- `for`: optional, on `review-release`, `hold-clear`, `issue-claim` only: the signature whose claim or hold it
  cancels (on `issue-claim`, the seat it takes over from).
- `pr`: `issue-claim` only, required: the open PR that holds the issue.
- `lane`: board acts only (`references/active-board.md`).

A format break adds `v=2`. No `v` means version 1.

## How readers match a tag

One anchored pattern: `^[ \t]*<!-- @aos action=\S+ .* -->`. A tag in mid-sentence is prose. `aos-tag.sh` appends the
signature as the last visible line. It strips a copy only from the end of the body.

## Claims and holds

- A `review-claim` stands until a `review-release` by the same agent, or one whose `for=` names the claimant.
- A release with no `for=` from an agent that never claimed this PR cancels every standing claim. To recover one dead
  seat and keep its neighbors, use `for=`.
- A `hold` stands per seat. A `hold-clear` clears it when posted by its poster, when `for=` names that seat, or when
  it comes from an agent that never held this PR and names nobody.
- `finding-ack` comes from any agent but the finder. One ack clears the findings it names.

## Issue claims

An issue is taken while an open PR body links it: `Closes`, `Fixes`, `Resolves` or `Refs`, then `#N`. Bare `#N`
does not count. The body is the only record scripts read.

- Claim with `scripts/aos-claim-issue.py`: it opens a draft (`--branch`) or links an open PR (`--pr`), writes one link
  word per issue per line, and posts `issue-claim` on each issue. A stacked draft adds
  `--base <the lower PR's branch>`.
- A new draft uses `Closes` for all, or `Refs` for all with `--refs`. Mixed: open the draft for the closed ones,
  then `--pr <n>` for the others.
- `TAKEN` (exit 3): another seat's open PR links it. Read that PR. Drop the issue, or re-run with `--takeover` and
  tell that seat on its PR. Your own `AOS_AGENT` never stops you; for your own work under another signature, use
  `--takeover`.
- `COLLISION` (exit 3): a simultaneous claim won; the script took its write back. Re-run if still free.
- Exit 1 after `COLLISION`: the take-back failed. Remove the issue from that PR body by hand, or close the draft.
- Exit 1, no `COLLISION`: a later write failed. `--branch` with no `LINK|` line: re-run the same command. Otherwise
  re-run with `--pr <n>` on the PR `LINK|` names.
- Exit 2: nothing written; follow the `INSTRUMENT|` line (e.g. `pick another --branch`).
- Release: close the PR or remove the issue from its body.
- `scripts/aos-issues.py` lists taken issues; `--free` the rest.

## Rounds

`round-start` restarts the claim-age clock the sweep times out on. It is not exempt from silence after signoff.

## Reopens

A `reopen` cancels the standing signoff and removes `ci-signoff` where present. A conflict reopen (wording:
`SKILL.md`) starts a resolution verify, not a new round (`references/lifecycle.md`).

## Examples

Fragments, not live tags:

- Claim: `action=review-claim skill=pr-review-owner agent=rev-b42[pr-review-owner|opus:medium]@jmac23-3`
- Coordinator release for a dead owner: `action=review-release skill=pr-coordinator agent=<coordinator signature> for=rev-b42[pr-review-owner|opus:medium]@jmac23-3`
