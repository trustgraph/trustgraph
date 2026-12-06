#!/usr/bin/env bash
# Pre-merge verify for the PR fleet (AOS_VERIFY_CMD in .aos-pr-skills.env).
#
#   usage: scripts/verify-pr.sh <pr> <head-sha>
#
# Checks, on the forge's current state of the PR:
#   1. The PR is open and its head is <head-sha> (nobody pushed since).
#   2. The PR's own base (its baseRefName, read here, never assumed) is an
#      ancestor of the head. If not, the base moved under the head: the
#      files the base changed since the merge base are compared with the
#      PR's files. Overlap fails; disjoint passes, with a row saying so.
#
# CI is not run here: the merger's `ci-signoff` run is the one CI run.
#
# Output: one row per check, then a last line `RESULT: OK` or
# `RESULT: FAILED`. Exit 0 only on OK; 1 on FAILED; 2 when a read fails.
set -uo pipefail

ME="verify-pr.sh"
usage() { printf 'usage: %s <pr> <head-sha>\n' "$ME" >&2; exit 2; }
fail() { printf 'FAIL: %s\n' "$*"; printf 'RESULT: FAILED\n'; exit 1; }
broken() { printf '%s: %s\n' "$ME" "$*" >&2; printf 'RESULT: FAILED (could not check: %s)\n' "$*"; exit 2; }

PR="${1:-}"; HEAD="${2:-}"
case "$PR" in '' | *[!0-9]*) usage ;; esac
case "$HEAD" in '' | *[!0-9a-f]*) usage ;; esac

command -v gh >/dev/null || broken "gh not on PATH"
command -v jq >/dev/null || broken "jq not on PATH"

pr_json="$(gh pr view "$PR" --json state,headRefOid,baseRefName,files 2>&1)" || broken "cannot read PR $PR: $pr_json"
state="$(jq -r .state <<<"$pr_json")"
live_head="$(jq -r .headRefOid <<<"$pr_json")"
base="$(jq -r .baseRefName <<<"$pr_json")"

[ "$state" = OPEN ] || fail "PR $PR is $state, not OPEN"
printf 'OK: PR %s is open\n' "$PR"

case "$live_head" in
  "$HEAD"*) printf 'OK: head is %s\n' "$live_head" ;;
  *) fail "PR $PR head is $live_head, not $HEAD (pushed since?)" ;;
esac

git fetch -q origin "$base" "$live_head" 2>/dev/null || broken "git fetch origin $base $live_head failed"
base_sha="$(git rev-parse "origin/$base")" || broken "cannot resolve origin/$base"

if git merge-base --is-ancestor "$base_sha" "$live_head"; then
  printf 'OK: %s is an ancestor of head\n' "$base"
  printf 'RESULT: OK\n'
  exit 0
fi

mb="$(git merge-base "$base_sha" "$live_head")" || broken "no merge base between origin/$base and $live_head"
base_files="$(git diff --name-only "$mb" "$base_sha" | sort -u)"
pr_files="$(git diff --name-only "$mb" "$live_head" | sort -u)"
overlap="$(comm -12 <(printf '%s\n' "$base_files") <(printf '%s\n' "$pr_files") | sed '/^$/d')"
if [ -n "$overlap" ]; then
  fail "$base moved under head, and changed files this PR also changes: $(tr '\n' ' ' <<<"$overlap")"
fi
printf 'OK: %s moved under head, on files disjoint from this PR\n' "$base"
printf 'RESULT: OK\n'
exit 0
