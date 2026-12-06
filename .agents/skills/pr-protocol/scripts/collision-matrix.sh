#!/usr/bin/env bash
# collision-matrix.sh [<pr>...] — file overlap across PRs, for merge ordering.
#
# With no arguments: every open non-draft PR. Output, in order:
#   COLLIDE|<a>|<b>|<n_shared>|<up to 3 shared paths, comma-joined>
#   FILES|<pr>|<file count>
#   ORDER|<pr,pr,...>   ordering hint: colliding PRs first, widest first
#
# The order is a hint for the coordinator's merge batch — land the widest
# colliding PR first so the narrower ones rebase onto it, not the reverse.
# Written for bash 3.2 (the macOS system bash): no mapfile, no empty-array
# expansion under `set -u`.
set -euo pipefail

err() { echo "COLLISION-ERROR $*" >&2; }

TMP="$(mktemp -d "${TMPDIR:-/tmp}/aos-collision-XXXXXX")"
trap 'rm -rf "$TMP"' EXIT

WANT="$TMP/.want"
: > "$WANT"

if [ "$#" -gt 0 ]; then
  for pr in "$@"; do printf '%s\n' "$pr" >> "$WANT"; done
else
  # Read one more than the cap: a full list means PRs may be missing, so refuse.
  LIMIT=500
  gh pr list --state open --limit "$((LIMIT + 1))" --json number,isDraft \
      --jq '.[] | "\(.number) \(.isDraft)"' > "$TMP/.all" 2>/dev/null || {
    err "gh-pr-list-failed"; exit 2; }
  if [ "$(wc -l < "$TMP/.all" | tr -d ' ')" -gt "$LIMIT" ]; then
    err "gh-pr-list-full limit=$LIMIT"; exit 2
  fi
  awk '$2 == "false" { print $1 }' "$TMP/.all" > "$WANT"
fi

OKLIST="$TMP/.ok"
: > "$OKLIST"
while read -r pr; do
  [ -n "$pr" ] || continue
  if gh api --paginate "repos/{owner}/{repo}/pulls/${pr}/files" --jq '.[].filename' 2>/dev/null \
      | LC_ALL=C sort -u > "$TMP/f.$pr"; then
    printf '%s\n' "$pr" >> "$OKLIST"
  else
    err "gh-pr-view-files-failed pr=$pr"
    rm -f "$TMP/f.$pr"
  fi
done < "$WANT"

if [ ! -s "$OKLIST" ]; then
  echo "ORDER|"
  exit 0
fi

COLLIDERS="$TMP/.colliders"
: > "$COLLIDERS"

while read -r a; do
  while read -r b; do
    [ "$b" -gt "$a" ] 2>/dev/null || continue
    shared="$(LC_ALL=C comm -12 "$TMP/f.$a" "$TMP/f.$b")"
    [ -n "$shared" ] || continue
    cnt="$(printf '%s\n' "$shared" | wc -l | tr -d ' ')"
    head3="$(printf '%s\n' "$shared" | head -3 | paste -sd, -)"
    echo "COLLIDE|$a|$b|$cnt|$head3"
    printf '%s\n%s\n' "$a" "$b" >> "$COLLIDERS"
  done < "$OKLIST"
done < "$OKLIST"

while read -r pr; do
  echo "FILES|$pr|$(wc -l < "$TMP/f.$pr" | tr -d ' ')"
done < "$OKLIST"

# Widest first, colliding PRs ahead of disjoint ones.
{
  for group in colliding disjoint; do
    while read -r pr; do
      if grep -qx -- "$pr" "$COLLIDERS" 2>/dev/null; then
        [ "$group" = "colliding" ] || continue
      else
        [ "$group" = "disjoint" ] || continue
      fi
      printf '%s %s\n' "$(wc -l < "$TMP/f.$pr" | tr -d ' ')" "$pr"
    done < "$OKLIST" | LC_ALL=C sort -k1,1nr -k2,2n | while read -r _cnt pr; do
      printf '%s\n' "$pr"
    done
  done
} > "$TMP/.order"

echo "ORDER|$(paste -sd, - < "$TMP/.order")"
