#!/usr/bin/env bash
# Extract one issue's brief — body AND all comments — into a file the working
# agent reads in one call. `gh issue view` renders differently in a TTY than
# piped, so scripts read --json, never the pretty form.
#
# Usage: issue-brief.sh <issue> [OUTFILE]
# Default OUTFILE: <workspace issue-N>/brief.md
set -euo pipefail

[ $# -ge 1 ] && [ $# -le 2 ] || { echo "usage: issue-brief.sh <issue> [OUTFILE]" >&2; exit 2; }
n=$1

if [ $# -eq 2 ]; then out=$2
else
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
  dir="$base/issue-$n"
  mkdir -p "$dir"; printf '*\n' > "$base/.gitignore"
  out="$dir/brief.md"
fi

gh issue view "$n" --json number,title,state,labels,body,comments \
  --template '# Issue #{{.number}}: {{.title}} ({{.state}})
labels: {{range .labels}}{{.name}} {{end}}

## Body

{{.body}}

## Comments ({{len .comments}})
{{range .comments}}
--- {{.author.login}} ---
{{.body}}
{{end}}' > "$out"

[ -s "$out" ] || { echo "empty brief for issue ${n}" >&2; exit 3; }
echo "wrote ${out}: $(wc -l < "$out" | tr -d ' ') lines"
