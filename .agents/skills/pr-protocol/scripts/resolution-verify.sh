#!/usr/bin/env bash
# What did a conflict-resolution merge change beyond the merge git would have
# made on its own? Two questions, one replay.
#
#   usage: resolution-verify.sh <signoff-head> <merged-head> --base <ref> [--out <file>]
#          resolution-verify.sh --scope <head> --base <ref> [--fetch <pr>]
#
#   exit 0  an answer is on stdout — CLEAN, READ, AUTHOR or NONE
#   exit 1  STOP — the merged head is not the resolution shape
#   exit 2  INSTRUMENT — a read failed, so there is no answer
#
# The last line is always `RESULT: ...`.
#
# THE REPLAY, NOT `diff-tree --cc`. A merge commit's `--cc` diff lists the
# files whose result differs from BOTH parents, so a conflicted file resolved
# by taking one side whole is not in it, and neither is an unconflicted file
# the author quietly reverted to their own side. Both shapes are one reviewed
# tree pretending to be another. `git merge-tree --write-tree` replays the
# merge exactly as git would have made it — conflict markers and all — and
# the paths where the author's tree differs from THAT tree are precisely the
# hand edits: the conflicted files (expected) plus anything else (EXTRA, and
# never expected). Measured on the resolution merge 081f5b7b (2026-09-10):
# `--cc` empty, one conflicted file taken whole from the first parent.
#
# SAME OR READ, PER PATH. A hand edit is CLEAN when the PR's change to that
# path over main after the resolution — `git diff <second parent> <merged>` —
# has the same +/- lines as the change the reviewer signed off —
# `git diff <merge-base> <signoff head>`. Then the resolution put exactly
# the reviewed hunks on top of main and nothing else. Anything else is READ:
# one reader reads those hunks, from the file `--out` names, and no more than
# those.
#
# --scope answers the merger's earlier question: the forge refused the
# bring-forward, so which paths go back to the author? Every conflicted one.
# A conflict needs both sides to have touched the path, so "a file the PR
# never changed" is not a class here. NONE is GitHub naming a conflict that
# a real git merge does not see.
set -uo pipefail

ME="resolution-verify.sh"
finish() { printf 'RESULT: %s\n' "$*"; }
stop()       { finish "STOP — $*"; exit 1; }
instrument() { finish "INSTRUMENT — $*"; exit 2; }

# NO DEFAULT BASE. Every caller has the PR in hand and so has its
# `baseRefName`; a default silently replays the merge against `main` for a
# stacked PR, and the answer — CLEAN, READ or STOP — is about the wrong two
# trees while reading exactly like the right one. An unnamed base is a caller
# that did not decide, which is an INSTRUMENT refusal, not a guess.
MODE=verify; SIGNOFF=""; MERGED=""; HEAD_IN=""; BASE=""; OUT=""; FETCH=""
while [ $# -gt 0 ]; do
  case "$1" in
    --scope) MODE=scope; HEAD_IN="${2:-}"; [ -n "$HEAD_IN" ] || instrument "--scope needs a head"; shift 2 ;;
    --base) BASE="${2:-}"; [ -n "$BASE" ] || instrument "--base needs a ref"; shift 2 ;;
    --out) OUT="${2:-}"; [ -n "$OUT" ] || instrument "--out needs a path"; shift 2 ;;
    --fetch) FETCH="${2:-}"; case "$FETCH" in ''|*[!0-9]*) instrument "--fetch needs a PR number" ;; esac; shift 2 ;;
    -h|--help) sed -n '2,11p' "$0"; exit 0 ;;
    -*) instrument "unknown flag: $1" ;;
    *) if [ -z "$SIGNOFF" ]; then SIGNOFF="$1"; elif [ -z "$MERGED" ]; then MERGED="$1"
       else instrument "unexpected argument: $1"; fi; shift ;;
  esac
done
[ -n "$BASE" ] || instrument "--base <ref> is required — pass the PR's own baseRefName (\`gh pr view <pr> --json baseRefName\`), never a remembered branch"

command -v git >/dev/null || instrument "git not on PATH"
git rev-parse --git-dir >/dev/null 2>&1 || instrument "not inside a git checkout"
# `merge-tree --write-tree` is the replay; it arrived in git 2.38.
GV="$(git --version | sed -n 's/^git version \([0-9]*\)\.\([0-9]*\).*/\1 \2/p')"
set -- ${GV:-0 0}
[ "$1" -gt 2 ] || { [ "$1" -eq 2 ] && [ "$2" -ge 38 ]; } \
  || instrument "git merge-tree has no --write-tree here ($(git --version)) — the replay needs git 2.38 or newer"

resolve() {  # resolve <name> <what> — sets SHA, or INSTRUMENT
  # A global, never a command substitution: `instrument` exits, and an exit
  # inside `$(...)` ends the subshell only, leaving the RESULT line as the sha.
  SHA="$(git rev-parse --verify --quiet "$1^{commit}" 2>/dev/null)" || SHA=""
  [ -n "$SHA" ] || instrument "$2 '$1' names no commit this checkout can see — fetch it first"
}
short() { printf '%s' "${1:0:8}"; }

# Paths come back raw with -z: without it git C-quotes a non-ASCII path
# ("\303\251.txt"), and that string names no file. A pathspec is literal for
# the same reason: a `*` in a path is a character, not a glob.
export GIT_LITERAL_PATHSPECS=1
WORK="$(mktemp -d)" || instrument "cannot make a temp dir"
trap 'rm -rf "$WORK"' EXIT

# nul_lines: NUL-ended fields (git -z) on stdin, one per line on stdout. A
# field holding a newline cannot be a line: print the marker, so the caller
# refuses instead of reading two paths.
NL_MARK="<newline in path>"
nul_lines() { local f; while IFS= read -r -d '' f; do
  case "$f" in *$'\n'*) printf '%s\n' "$NL_MARK" ;; *) printf '%s\n' "$f" ;; esac
done; }
no_newline_paths() {  # no_newline_paths <list> <what>
  case "$1" in *"$NL_MARK"*) instrument "a path in $2 holds a newline; this script reads one path per line" ;; esac
}

# The replay. Sets AUTO_TREE and CONFLICTS (newline-joined paths, may be
# empty). Exit 1 from merge-tree means conflicts, not failure; anything
# above 1 is a broken read.
replay() {  # replay <ours> <theirs>
  local rc f
  git merge-tree --write-tree -z --name-only "$1" "$2" >"$WORK/mt" 2>"$WORK/mt.err"; rc=$?
  [ "$rc" -le 1 ] || instrument "git merge-tree failed ($rc): $(head -n 1 "$WORK/mt.err")"
  # -z: the tree oid, then each conflicted path, each NUL-ended; an empty
  # field ends the paths, and the messages after it are not read.
  AUTO_TREE=""; CONFLICTS=""
  { IFS= read -r -d '' AUTO_TREE
    while IFS= read -r -d '' f && [ -n "$f" ]; do
      case "$f" in *$'\n'*) f="$NL_MARK" ;; esac
      CONFLICTS="$CONFLICTS$f"$'\n'
    done; } <"$WORK/mt"
  case "$AUTO_TREE" in *[!0-9a-f]*|'') instrument "merge-tree printed no tree: $(head -c 80 "$WORK/mt" | tr '\0' ' ')" ;; esac
  # rc 0 prints no paths, so CONFLICTS stays empty.
  CONFLICTS="$(printf '%s' "$CONFLICTS" | LC_ALL=C sort -u)"
  no_newline_paths "$CONFLICTS" "the conflicts"
}

# ── --scope ──────────────────────────────────────────────────────────────────
if [ "$MODE" = scope ]; then
  [ -z "$SIGNOFF" ] || instrument "--scope takes one head, not positional shas"
  if [ -n "$FETCH" ]; then
    git fetch -q origin "refs/pull/$FETCH/head" >/dev/null 2>&1 || instrument "cannot fetch refs/pull/$FETCH/head"
    git fetch -q origin "${BASE#origin/}" >/dev/null 2>&1 || instrument "cannot fetch ${BASE#origin/}"
  fi
  resolve "$HEAD_IN" "head"; HEAD_SHA="$SHA"
  resolve "$BASE" "base"; BASE_SHA="$SHA"
  MB="$(git merge-base "$HEAD_SHA" "$BASE_SHA" 2>/dev/null)" || instrument "no merge-base between $(short "$HEAD_SHA") and $BASE"
  replay "$HEAD_SHA" "$BASE_SHA"
  printf 'HEAD: %s  BASE: %s (%s)  MERGE-BASE: %s\n' "$(short "$HEAD_SHA")" "$BASE" "$(short "$BASE_SHA")" "$(short "$MB")"
  if [ -z "$CONFLICTS" ]; then
    printf 'CONFLICTS: none\n'
    finish "NONE"; exit 0
  fi
  AUTHOR="$(printf '%s\n' "$CONFLICTS" | paste -sd' ' -)"
  printf 'CONFLICTS: %s\n' "$AUTHOR"
  finish "AUTHOR $AUTHOR"
  exit 0
fi

# ── verify ───────────────────────────────────────────────────────────────────
[ -n "$SIGNOFF" ] && [ -n "$MERGED" ] || instrument "usage: $ME <signoff-head> <merged-head> --base <ref> [--out <file>]"
resolve "$SIGNOFF" "signoff head"; SIGNOFF_SHA="$SHA"
resolve "$MERGED" "merged head"; MERGED_SHA="$SHA"
resolve "$BASE" "base"; BASE_SHA="$SHA"

# The shape: one merge commit, first parent the signoff head, second parent
# on the base. Anything else is a push since signoff and a round, not a
# resolution verify.
PARENTS="$(git rev-list --parents -n 1 "$MERGED_SHA" | cut -d' ' -f2-)"
set -- $PARENTS
[ $# -eq 2 ] || stop "$(short "$MERGED_SHA") has $# parent(s), not two — not a resolution merge"
P1="$1"; P2="$2"
if [ "$P1" != "$SIGNOFF_SHA" ]; then
  stop "the first parent of $(short "$MERGED_SHA") is $(short "$P1"), not the signoff head $(short "$SIGNOFF_SHA") — a push since signoff: run a review round, not a resolution verify"
fi
git merge-base --is-ancestor "$P2" "$BASE_SHA" 2>/dev/null \
  || stop "the second parent $(short "$P2") is not on ${BASE#origin/} — not a merge of ${BASE#origin/}"
MB="$(git merge-base "$P1" "$P2" 2>/dev/null)" || instrument "no merge-base between the parents"

replay "$P1" "$P2"
MERGED_TREE="$(git rev-parse "$MERGED_SHA^{tree}")"
# Every path where the author's tree differs from git's own merge.
PATHS="$(git diff -z --no-renames --name-only "$AUTO_TREE" "$MERGED_TREE" 2>/dev/null | nul_lines | LC_ALL=C sort -u)" \
  || instrument "cannot diff the replayed tree against the merged tree"
no_newline_paths "$PATHS" "the hand edits"
# -z: the merge's own sha is the first field, then its paths.
CC="$(git diff-tree -z --cc --name-only "$MERGED_SHA" | nul_lines | tail -n +2 | LC_ALL=C sort -u)"
EXTRA="$(LC_ALL=C comm -23 <(printf '%s\n' "$PATHS" | sed '/^$/d') <(printf '%s\n' "$CONFLICTS" | sed '/^$/d'))"

join() { printf '%s\n' "$1" | sed '/^$/d' | paste -sd' ' -; }
printf 'SHAPE: %s = merge(%s signoff head, %s on %s)  merge-base %s\n' \
  "$(short "$MERGED_SHA")" "$(short "$P1")" "$(short "$P2")" "${BASE#origin/}" "$(short "$MB")"
printf 'CONFLICTS: %s\n' "$([ -n "$CONFLICTS" ] && join "$CONFLICTS" || echo none)"
printf 'CC: %s\n' "$([ -n "$CC" ] && join "$CC" || echo none)"
printf 'EXTRA: %s\n' "$([ -n "$EXTRA" ] && join "$EXTRA" || echo none)"

# Per path: the reviewed hunks vs the hunks now sitting on main.
hunks() { git diff --no-renames --unified=0 "$1" "$2" -- "$3" | grep -E '^[-+]' | grep -vE '^(\+\+\+|---) '; }
READ=""; SAME=""; NPATH=0; NREAD=0
[ -z "$OUT" ] || : > "$OUT" || instrument "cannot write $OUT"
while IFS= read -r p; do
  [ -n "$p" ] || continue
  NPATH=$((NPATH + 1))
  reviewed="$(hunks "$MB" "$P1" "$p")"
  over_main="$(hunks "$P2" "$MERGED_SHA" "$p")"
  if [ "$reviewed" = "$over_main" ]; then
    printf 'PATH: %s  SAME — the reviewed hunks sit on main unchanged\n' "$p"
    SAME="${SAME:+$SAME }$p"
  else
    printf 'PATH: %s  READ — the hunks over main are not the reviewed hunks\n' "$p"
    READ="${READ:+$READ }$p"
    NREAD=$((NREAD + 1))
    if [ -n "$OUT" ]; then
      {
        printf '### %s\n\n## reviewed: %s..%s (merge-base..signoff head)\n' "$p" "$(short "$MB")" "$(short "$P1")"
        git diff --no-renames "$MB" "$P1" -- "$p"
        printf '\n## over main: %s..%s (second parent..merged head)\n' "$(short "$P2")" "$(short "$MERGED_SHA")"
        git diff --no-renames "$P2" "$MERGED_SHA" -- "$p"
        printf '\n'
      } >> "$OUT"
    fi
  fi
done <<EOF
$PATHS
EOF
[ -z "$OUT" ] || printf 'DIFF: %s\n' "$OUT"

if [ -z "$READ" ]; then
  finish "CLEAN $NPATH path(s) differ from git's merge, each with only the reviewed hunks — signoff at $(short "$SIGNOFF_SHA") stands; re-post it at $(short "$MERGED_SHA")"
else
  # Counted, never `wc -w`: a path may hold a space.
  finish "READ $NREAD path(s): $READ — one reader, those hunks only$([ -n "$EXTRA" ] && printf '; EXTRA is a hand edit outside every conflict' || true)"
fi
exit 0
