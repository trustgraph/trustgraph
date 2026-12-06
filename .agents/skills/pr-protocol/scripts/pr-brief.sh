#!/usr/bin/env bash
# Extract one PR's brief into a file the dispatched agent reads in one call,
# so the PR body never has to be pasted through the dispatcher's context.
# Adapted from superpowers task-brief.
#
# Usage: pr-brief.sh <pr> [OUTFILE]
# Default OUTFILE: <workspace>/brief.md
#
# For each issue the body links (Closes, Fixes, Resolves, Refs), a comment that
# starts "consolidated into this issue" or "folded into this issue" folds the
# issues it names into that one. The brief and stdout get one line per folded
# issue: FOLDED|<n>|into=<m>.
set -euo pipefail

[ $# -ge 1 ] && [ $# -le 2 ] || { echo "usage: pr-brief.sh <pr> [OUTFILE]" >&2; exit 2; }
pr=$1

if [ $# -eq 2 ]; then out=$2
else out="$("$(cd "$(dirname "$0")" && pwd)/aos-workspace.sh" "$pr")/brief.md"; fi

gh pr view "$pr" --json number,title,body,headRefName,headRefOid,baseRefName,isDraft,labels \
  --template '# PR #{{.number}}: {{.title}}

branch: {{.headRefName}} @ {{.headRefOid}} (base {{.baseRefName}}, draft={{.isDraft}})
labels: {{range .labels}}{{.name}} {{end}}

Shared scratchpad: name your files uniquely (body-'"$pr"'-<agent>.md), never a generic name like body.md.
' > "$out"

# The file list is the reader's denominator, so it must be complete:
# `--json files` caps at 100 with no truncation signal; paginate instead.
body="$(gh pr view "$pr" --json body --jq .body)"
{
  printf 'files: '
  gh api --paginate "repos/{owner}/{repo}/pulls/${pr}/files" --jq '.[].filename' | tr '\n' ' '
  printf '\n\n## Body\n\n%s\n' "$body"
} >> "$out"

# One comment per line; a cross-repo ref (owner/repo#n) is not a fold.
folded=""
for m in $(printf '%s\n' "$body" \
    | grep -oiE '(^|[^[:alnum:]_])(close[sd]?|fix(e[sd])?|resolve[sd]?|refs):?[[:space:]]+#[0-9]+' \
    | grep -oE '[0-9]+$' | sort -un); do
  if ! comments="$(gh api --paginate "repos/{owner}/{repo}/issues/${m}/comments" \
      --jq '.[].body | gsub("[\r\n]"; " ")')"; then
    echo "NOTE|could not read the comments of #${m}; its folds are unknown"
    continue
  fi
  for n in $(printf '%s\n' "$comments" | grep -iE '^[[:space:]]*(consolidated|folded) into this issue' \
      | grep -oE '(^|[^[:alnum:]_/])#[0-9]+' | grep -oE '[0-9]+$' | sort -un); do
    [ "$n" = "$m" ] || folded="${folded}FOLDED|${n}|into=${m}"$'\n'
  done
done
if [ -n "$folded" ]; then
  printf '\n## Folded issues\n\n%s' "$folded" >> "$out"
  printf '%s' "$folded"
fi

[ -s "$out" ] || { echo "empty brief for PR ${pr}" >&2; exit 3; }
echo "wrote ${out}: $(wc -l < "$out" | tr -d ' ') lines"
