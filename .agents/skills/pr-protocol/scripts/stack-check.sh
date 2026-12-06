#!/usr/bin/env bash
# stack-check.sh <pr>... — check a stack of PRs, bottom to top, and name the next PR that must merge its base.
#
# A stack is a chain of PRs, each based on the branch of the PR below it. Linear stacks only: a fork in the
# chain stops at base-mismatch. Run it from a checkout of the repo whose `origin` holds the PRs, after a lower
# PR moves (a push, a fix round, a merge of its own base).
#
# Output, one line per PR, then one NEXT line:
#   STACK|<pr>|base=<branch>|contains_lower=yes|no|-   (`-` on the bottom PR)
#   NEXT|<pr>|merge=<branch>                            the lowest PR whose head lacks the PR below it
#   NEXT|none                                           every PR holds the one below it
# Errors (exit 2, no NEXT line): ERROR|usage, ERROR|not-open|pr=<n> state=<s>,
#   ERROR|base-mismatch|pr=<n> base=<b> lower_head=<h>, ERROR|gh|..., ERROR|fetch|...,
#   ERROR|moved|pr=<n> gh=<oid> fetched=<oid> (a push landed during the run: run it again)
# Exit: 0 current; 1 a NEXT line names a PR; 2 an error.
set -uo pipefail

TMPERR="$(mktemp)"
trap 'rm -f "$TMPERR"' EXIT
err() { printf 'ERROR|%s\n' "$*"; exit 2; }

[ "$#" -ge 2 ] || err "usage|stack-check.sh <bottom-pr> <pr>... <top-pr> (two or more, bottom first)"
for n in "$@"; do
  [[ "$n" =~ ^[0-9]+$ ]] || err "usage|not a PR number: $n"
done

declare -a BASE HEAD OID
i=0
for n in "$@"; do
  row="$(gh pr view "$n" --json state,baseRefName,headRefName,headRefOid \
    --jq '[.state, .baseRefName, .headRefName, .headRefOid] | join(" ")' 2>"$TMPERR")" \
    || err "gh|pr=$n $(head -n 1 "$TMPERR")"
  read -r st BASE[i] HEAD[i] OID[i] <<<"$row"
  [ -n "${OID[i]:-}" ] || err "gh|pr=$n unreadable row: $row"
  [ "$st" = "OPEN" ] || err "not-open|pr=$n state=$st"
  # A private ref namespace: a fetch here never moves a branch the caller has checked out.
  git fetch -q --no-auto-maintenance origin "+refs/pull/$n/head:refs/aos/stack/$n" 2>/dev/null \
    || err "fetch|pr=$n ref=refs/pull/$n/head"
  fetched="$(git rev-parse -q --verify "refs/aos/stack/$n^{commit}")" || err "fetch|pr=$n ref missing after fetch"
  [ "$fetched" = "${OID[i]}" ] || err "moved|pr=$n gh=${OID[i]} fetched=$fetched"
  if [ "$i" -gt 0 ] && [ "${BASE[i]}" != "${HEAD[i-1]}" ]; then
    err "base-mismatch|pr=$n base=${BASE[i]} lower_head=${HEAD[i-1]}"
  fi
  i=$((i + 1))
done

next=""
i=0
for n in "$@"; do
  if [ "$i" -eq 0 ]; then
    c="-"
  elif git merge-base --is-ancestor "${OID[i-1]}" "${OID[i]}"; then
    c="yes"
  else
    c="no"
    [ -n "$next" ] || next="NEXT|$n|merge=${BASE[i]}"
  fi
  printf 'STACK|%s|base=%s|contains_lower=%s\n' "$n" "${BASE[i]}" "$c"
  i=$((i + 1))
done

if [ -n "$next" ]; then
  printf '%s\n' "$next"
  exit 1
fi
printf 'NEXT|none\n'
