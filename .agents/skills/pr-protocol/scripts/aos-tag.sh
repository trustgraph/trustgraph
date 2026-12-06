#!/usr/bin/env bash
# Post one @aos protocol comment and PROVE it landed intact.
#
#   usage: aos-tag.sh <number> <action> --body-file <f> [--head <sha>] [--ids <i,j>]
#                     [--for <signature>] [--lane <name>] [--pr <n>]
#          <number> is the PR, issue or board issue number. A short --head
#          sha that git resolves to one commit is expanded.
#   env:   AOS_AGENT  full signature `<id>[<role>|<model>:<effort>]@<machine>`
#          AOS_SKILL  the skill generating the comment
#
#   exit 0  posted and verified; the forge comment id is on stdout
#   exit 1  the post failed, or the round-trip did not match
#   exit 2  usage / environment
#
# WHY THE READ-BACK IS NOT OPTIONAL. The tag is an HTML comment, so the
# RENDERED view shows nothing whether the tag is perfect or destroyed — a
# mangled tag is invisible to every human who looks at the thread, and the
# scripts that read the tag simply see a comment that never happened. The only
# surface that can tell the two apart is the RAW body fetched back by id, so
# this posts, re-reads, and compares the exact line. `-F body=@-` (stdin, never
# an inline `-f body='...'`) is the other half: a body carrying backticks
# interpolated into a shell argument EXECUTES.
#
# The tag is compared as a WHOLE LINE. Line-initial is what pr-protocol
# requires and what the readers anchor on, so a tag that survived but landed
# mid-line is a failure here, loudly, rather than a comment that quietly reads
# as untagged forever.
set -euo pipefail

ME="aos-tag.sh"
die() { printf '%s: %s\n' "$ME" "$*" >&2; exit 2; }
fail() { printf '%s: %s\n' "$ME" "$*" >&2; exit 1; }
USAGE="usage: $ME <number> <action> --body-file <f> [--head <sha>] [--ids <i,j>] [--for <signature>] [--lane <name>] [--pr <n>]
  <number>: the PR, issue or board issue number"

# ── the vocabulary ───────────────────────────────────────────────────────────
#
# The two action tables (PR acts in pr-protocol/SKILL.md, then board acts in
# references/active-board.md), verbatim. An action outside it is refused: this
# is the WRITE side, where an unknown token is a typo the author can still fix.
# (The read side does the opposite and admits unknowns loudly — an excluded set
# there, an admitted set here, and the asymmetry is the point.)
ACTIONS=" assign review-claim review-release round-start verdict finding finding-ack hold hold-clear signoff reopen split-request issue-claim director-claim register directive lane-report design-done stand-down "
# issue-claim is posted on an ISSUE and names the PR that holds it (pr=).
PR_ACTIONS=" issue-claim "
# Board actions that address a lane, and the one that may address every lane.
LANE_ACTIONS=" register directive lane-report "
# Actions the protocol marks as ASSERTING a head. Without head= on these,
# staleness stops being script-decidable and every reader has to guess.
HEAD_ACTIONS=" round-start verdict finding finding-ack hold-clear signoff "

PR=""; ACTION=""; BODY_FILE=""; HEAD=""; IDS=""; FOR=""; LANE=""; FOR_PR=""
while [ $# -gt 0 ]; do
  case "$1" in
    --body-file) BODY_FILE="${2:-}"; [ -n "$BODY_FILE" ] || die "--body-file needs a path"; shift 2 ;;
    --head) HEAD="${2:-}"; [ -n "$HEAD" ] || die "--head needs a sha"; shift 2 ;;
    --ids) IDS="${2:-}"; [ -n "$IDS" ] || die "--ids needs a list"; shift 2 ;;
    --for) FOR="${2:-}"; [ -n "$FOR" ] || die "--for needs a signature"; shift 2 ;;
    --lane) LANE="${2:-}"; [ -n "$LANE" ] || die "--lane needs a name"; shift 2 ;;
    --pr) FOR_PR="${2:-}"; [ -n "$FOR_PR" ] || die "--pr needs a number"; shift 2 ;;
    -h|--help) sed -n '2,13p' "$0"; exit 0 ;;
    -*) die "unknown flag: $1" ;;
    *) if [ -z "$PR" ]; then
         case "$1" in ''|*[!0-9]*) die "not a number: $1
$USAGE" ;; esac
         PR="$1"
       elif [ -z "$ACTION" ]; then ACTION="$1"; else die "unexpected argument: $1"; fi; shift ;;
  esac
done

[ -n "$PR" ] && [ -n "$ACTION" ] && [ -n "$BODY_FILE" ] \
  || die "$USAGE"
case "$ACTIONS" in *" $ACTION "*) : ;; *) die "unknown action: $ACTION (see pr-protocol/SKILL.md)" ;; esac
[ -f "$BODY_FILE" ] || die "no such body file: $BODY_FILE"
[ -s "$BODY_FILE" ] || die "body file is empty: $BODY_FILE"

[ -n "${AOS_AGENT:-}" ] || die "AOS_AGENT unset — mint your signature first"
[ -n "${AOS_SKILL:-}" ] || die "AOS_SKILL unset"
# The signature must survive as ONE token inside the tag and as the visible
# last line. A bare id ("rev-b42") parses fine and is wrong; the shape check is
# what catches it. `-->` anywhere would truncate the tag.
case "$AOS_AGENT" in
  *" "*|*"	"*) die "AOS_AGENT must not contain whitespace: $AOS_AGENT" ;;
  *"-->"*) die "AOS_AGENT must not contain '-->': $AOS_AGENT" ;;
esac
printf '%s' "$AOS_AGENT" | grep -Eq '^[^[:space:]]+\[[^]]+\]@[^[:space:]]+$' \
  || die "AOS_AGENT is not a full signature '<id>[<role>|<model>:<effort>]@<machine>': $AOS_AGENT"
case "$AOS_SKILL" in
  *" "*|*"-->"*) die "AOS_SKILL must be a bare skill name: $AOS_SKILL" ;;
esac

# ids= is finding-ack's alone, and it names FORGE COMMENT IDS — never list
# position, never a sha. Anything but comma-joined integers is refused.
if [ "$ACTION" = finding-ack ]; then
  [ -n "$IDS" ] || die "finding-ack requires --ids <comment-id>[,<comment-id>...]"
  printf '%s' "$IDS" | grep -Eq '^[0-9]+(,[0-9]+)*$' \
    || die "--ids must be comma-joined integers (forge comment ids), got: $IDS"
elif [ -n "$IDS" ]; then
  die "--ids is finding-ack's only (pr-protocol); got action=$ACTION"
fi

# for= names the one seat a recovery act nulls (pr-protocol); only the two
# nulling actions carry it, and it must be a signature a reader can match.
if [ -n "$FOR" ]; then
  case "$ACTION" in
    review-release|hold-clear|issue-claim) : ;;
    *) die "--for is review-release, hold-clear and issue-claim's only (pr-protocol); got action=$ACTION" ;;
  esac
  case "$FOR" in *"-->"*) die "--for must not contain '-->': $FOR" ;; esac
  printf '%s' "$FOR" | grep -Eq '^[^[:space:]]+\[[^]]+\]@[^[:space:]]+$' \
    || die "--for must be a full signature '<id>[<role>|<model>:<effort>]@<machine>': $FOR"
fi

# lane= is the board's address field (pr-protocol/references/active-board.md): required
# on the actions that address a lane, optional on stand-down, refused on PR
# actions so a lane never leaks into the merge gate's vocabulary.
case "$LANE_ACTIONS" in
  *" $ACTION "*) [ -n "$LANE" ] || die "action=$ACTION needs --lane <name>" ;;
esac
if [ -n "$LANE" ]; then
  case "$LANE_ACTIONS stand-down " in
    *" $ACTION "*) : ;;
    *) die "--lane is a board action's only (register, directive, lane-report, stand-down); got action=$ACTION" ;;
  esac
  printf '%s' "$LANE" | grep -Eq '^[a-z0-9-]+$' \
    || die "--lane must be lowercase letters, digits, hyphens: $LANE"
  if [ "$LANE" = all ] && [ "$ACTION" != directive ]; then
    die "--lane all is directive's only; got action=$ACTION"
  fi
fi

# pr= is issue-claim's alone: the open PR whose body links the issue.
case "$PR_ACTIONS" in
  *" $ACTION "*) [ -n "$FOR_PR" ] || die "action=$ACTION needs --pr <n>" ;;
  *) [ -z "$FOR_PR" ] || die "--pr is issue-claim's only (pr-protocol); got action=$ACTION" ;;
esac
case "$FOR_PR" in *[!0-9]*) die "--pr must be a number: $FOR_PR" ;; esac

case "$HEAD_ACTIONS" in
  *" $ACTION "*) [ -n "$HEAD" ] || die "action=$ACTION asserts a head: pass --head <40-char sha>" ;;
esac
if [ -n "$HEAD" ]; then
  # FULL 40-char sha, always. A short sha compares unequal to the forge's
  # headRefOid, so every reader downstream would call a current head STALE —
  # a wrong answer that looks like a real one. A short hex sha that git
  # resolves to one commit is expanded; a ref name never is.
  if printf '%s' "$HEAD" | grep -Eq '^[0-9a-f]{4,39}$'; then
    FULL="$(git rev-parse -q --verify "$HEAD^{commit}" 2>/dev/null)" || FULL=""
    # A branch or tag named like hex resolves to the ref: keep only a prefix match.
    if [ -n "$FULL" ] && [ "${FULL#"$HEAD"}" != "$FULL" ]; then
      printf '%s: --head %s is %s\n' "$ME" "$HEAD" "$FULL" >&2
      HEAD="$FULL"
    fi
  fi
  printf '%s' "$HEAD" | grep -Eq '^[0-9a-f]{40}$' \
    || die "--head must be a full 40-char sha, or a short one git resolves to one commit; got: $HEAD"
fi

command -v gh >/dev/null || die "gh not on PATH"
REPO="$(gh repo view --json nameWithOwner --jq .nameWithOwner 2>/dev/null)" || REPO=""
[ -n "$REPO" ] || die "cannot resolve the repo — run inside a checkout gh can see"

TAG="<!-- @aos action=$ACTION skill=$AOS_SKILL agent=$AOS_AGENT"
if [ -n "$LANE" ]; then TAG="$TAG lane=$LANE"; fi
if [ -n "$HEAD" ]; then TAG="$TAG head=$HEAD"; fi
if [ -n "$IDS" ]; then TAG="$TAG ids=$IDS"; fi
if [ -n "$FOR_PR" ]; then TAG="$TAG pr=$FOR_PR"; fi
if [ -n "$FOR" ]; then TAG="$TAG for=$FOR"; fi
TAG="$TAG -->"

TMP="$(mktemp "${TMPDIR:-/tmp}/aos-tag.XXXXXX")" || die "mktemp failed"
RAW="$(mktemp "${TMPDIR:-/tmp}/aos-raw.XXXXXX")" || die "mktemp failed"
ERR="$(mktemp "${TMPDIR:-/tmp}/aos-err.XXXXXX")" || die "mktemp failed"
trap 'rm -f "$TMP" "$RAW" "$ERR"' EXIT

# `$(cat …)` drops trailing newlines, which is what lets the visible signature
# be the last line with exactly one blank line before it however the body file
# was written.
BODY="$(cat "$BODY_FILE")"

# The script owns the one true signature line, appended below — an author
# who also closed the body with it (pr-protocol/SKILL.md says the signature is the
# last visible line, which reads as an instruction to write it) would
# otherwise get it twice. Strip a trailing self-signature and any blank
# lines around it; loop so two self-signatures collapse to none, not one.
while :; do
  case "$BODY" in
    *$'\n') BODY="${BODY%$'\n'}"; continue ;;
  esac
  LASTLINE="${BODY##*$'\n'}"
  [ "$LASTLINE" = "$AOS_AGENT" ] || break
  if [ "$LASTLINE" = "$BODY" ]; then
    BODY=""
  else
    BODY="${BODY%"$LASTLINE"}"
    BODY="${BODY%$'\n'}"
  fi
done

printf '%s\n%s\n\n%s\n' "$TAG" "$BODY" "$AOS_AGENT" > "$TMP"

# gh's stderr stays out of the id: a gh can print a hint there on success.
ID="$(gh api "repos/$REPO/issues/$PR/comments" -F body=@- --jq .id < "$TMP" 2>"$ERR")" || fail "post failed: $(cat "$ERR")"
case "$ID" in ''|*[!0-9]*) fail "post returned no comment id: $ID" ;; esac

gh api "repos/$REPO/issues/comments/$ID" --jq .body > "$RAW" 2>/dev/null \
  || fail "posted $ID but could not read it back"
if ! grep -Fxq -- "$TAG" "$RAW"; then
  {
    printf '%s: tag did not survive the round trip on comment %s\n' "$ME" "$ID"
    printf '  expected line: %s\n' "$TAG"
    printf '  first line:    %s\n' "$(head -n 1 "$RAW")"
  } >&2
  exit 1
fi

printf '%s\n' "$ID"
