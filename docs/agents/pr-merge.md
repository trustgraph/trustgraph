# Merge policy

This file says how the repo merges signed-off PRs. The coordinator reads it at Stage 3, the merger before its list,
and a lane coordinator in board mode at "Merging". A rule here replaces the skill's default. A section that says
"None: skip this step." keeps the skill's default.

## Merge economy

1. **Code PRs land with `--bring-forward`.** CI is cheap here (about ten minutes, free runners), and the base
   (`next`) is not yet gated by a release. So every PR that is not docs-only lands through `--bring-forward`: the
   update-branch, the verify (`scripts/verify-pr.sh`), and the one `ci-signoff` run on the merged head. It merges only
   on green.
2. **Docs-only PRs** (`docs/DEVELOPMENT.md`, "Docs-only PRs") land as is, with no CI run.
3. **The review owner does not add `ci-signoff` at signoff.** The merger adds it at landing.
4. **Wave size:** up to 4 PRs per merge dispatch. Land in the coordinator's collision-matrix order.
5. **Gating the base:** none after a wave beyond the CI runs above; CI also runs on every push to `next`. A red run
   on `next` stops the next wave until a fix lands; the coordinator files it as a `P0` `bug`.
6. **A red at landing:** the script's default (re-run once on a setup failure; a `Suite:` failure reopens the PR).

## Merge turn

None: skip this step.
