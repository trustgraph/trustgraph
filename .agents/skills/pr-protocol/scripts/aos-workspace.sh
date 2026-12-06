#!/usr/bin/env bash
# Resolve and ensure the working-tree directory the fleet uses for one PR's
# short-lived artifacts: briefs, review packages, handoff files. Print its
# absolute path. Adapted from superpowers sdd-workspace.
#
# One directory per PR (.aos/pr-<N>/), plus .aos/fleet/ for the coordinator,
# so no PR's artifacts can shadow another's. Lives in the working tree, not
# .git/ (agent writes to .git/ are denied) — a self-ignoring .gitignore keeps
# it out of status and commits without touching any tracked file.
#
# Single source of truth for the workspace location: pr-brief and
# review-package resolve through this, so they cannot drift apart.
#
# Usage: aos-workspace.sh <pr-number|fleet>
set -euo pipefail

[ $# -eq 1 ] || { echo "usage: aos-workspace.sh <pr-number|fleet>" >&2; exit 2; }

case "$1" in
  fleet) slug="fleet" ;;
  ''|*[!0-9]*) echo "not a PR number: $1" >&2; exit 2 ;;
  *) slug="pr-$1" ;;
esac

# The PRIMARY checkout, never the worktree. `--show-toplevel` answers with the
# worktree, so a workspace built under it is reaped with the tree, taking the
# handoff pr-protocol rests death-recovery on (#1207). `--path-format=absolute`
# makes the root ABSOLUTE, which is a different job from finding it: bare
# `--git-common-dir` is cwd-relative (`.git` at the root, `../.git` a level
# down) and its parent still resolves to the primary checkout for any
# cwd-relative consumer, so the workspace lands in the right place either
# way. What breaks without it is a path that LEAVES this process — one
# printed for a reader, or handed on to a caller with a different cwd.
. "$(dirname "${BASH_SOURCE[0]}")/lib/aos-env.sh"
base=$(aos_dir .)
dir="$base/$slug"
mkdir -p "$dir"
printf '*\n' > "$base/.gitignore"
cd "$dir" && pwd
