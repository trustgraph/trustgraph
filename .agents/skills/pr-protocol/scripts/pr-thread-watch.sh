#!/usr/bin/env bash
# One PR thread as a Monitor event stream: one line per CHANGE, silence
# otherwise.
#
#   usage: pr-thread-watch.sh [--poll SECONDS [--until-change] [--lifetime-m MIN]] [--state FILE] <pr-number>
#          (no --poll: emit the baseline once and exit; --until-change: exit
#          after the first poll that printed anything past the baseline;
#          --state: resume from FILE instead of a baseline, and keep it current;
#          --lifetime-m, default 115: end before the next poll would pass MIN minutes,
#          with `WATCH-END|rearm|state=<FILE or none>`; run the same command again)
#
#   exit 0  the PR reached a terminal state (MERGED or CLOSED), one-shot done,
#           --until-change heard its change, or --lifetime-m ran out
#   exit 2  usage
#
# A HARNESS THAT WAKES ONLY ON PROCESS EXIT HEARS A STREAM AT ITS END. Claude
# Code's background Bash is one: a streaming watch backgrounded there says
# nothing until the PR closes. `--until-change` is the shape for it — every
# line a poll prints past the baseline counts, WATCH-ERROR included, because
# a dead instrument is news too; re-arm after each wake WITH THE SAME
# `--state FILE`. A re-arm without it takes a fresh baseline, and whatever
# landed between the exit and the re-arm is absorbed into that baseline
# unheard; with it, the first poll compares against what the last run saw.
#
# STDOUT IS THE ONLY CHANNEL A MONITOR HEARS. stderr lands in a file nobody
# reads, so a dead instrument and a quiet PR are the same event unless this
# script makes them different — measured, a review sat unread for half an hour
# because the poll's jq had failed since its first iteration. Hence: every
# failed read prints `WATCH-ERROR …` ON STDOUT and the loop carries on, the
# first reading always emits (a watch that says nothing until something moves
# cannot be told apart from one that never started), and the EXIT trap
# announces any death this script did not choose. A caller who "fixes" this by
# exiting non-zero on a failed read puts the silence back.
#
# The corollary: a non-zero exit from a read must mean *I could not read* and
# nothing else. `gh pr checks` exits 8 while pending and `gh api` 404s on an
# unpushed branch; a watch that cries WATCH-ERROR on those is one nobody reads.
# Every test lives inside `--jq`, so the exit status is the fetch's alone —
# and `--jq` takes no external jq flags (no `--arg`), so anything variable is
# interpolated into the expression before gh sees it.
#
# NO PIPES ON THE EMIT PATH, and none around the state updates either. A pipe
# stage block-buffers events into 4KB clumps that arrive minutes late, and a
# `while read` behind a pipe runs in a SUBSHELL, so every "already seen" note
# it takes is discarded and each poll re-announces the same comment forever.
# Here-documents feed the loops; printf goes straight to stdout.
#
# BOTH CHANNELS. A verdict may land as a PR comment or as a pull-request
# REVIEW; `--json comments` does not return reviews, and reading one channel is
# how a 4,713-byte BLOCKS verdict sat unseen while the watch said all quiet.
# Ids here are the REST numeric ids that `ids=` acks cite — never the GraphQL
# node ids `gh pr view --json comments` hands back.
#
# `head=` IS THE ONLY FIELD A PUSH MOVES. A fix round that answers findings by
# pushing code moves no comment, no label and no suite — CI does not start
# until signoff — so without the head this watch cannot see a round land at
# all. It is not noise: emit-on-change costs one event per real push.
set -euo pipefail

ME="pr-thread-watch.sh"
DONE=0
die() { DONE=1; printf '%s: %s\n' "$ME" "$*" >&2; exit 2; }
bail() { printf 'WATCH-ERROR %s\n' "$*"; DONE=1; exit 0; }
trap 'rc=$?; if [ "$DONE" != 1 ]; then printf "WATCH-ERROR %s died unexpectedly (rc=%s)\n" "$ME" "$rc"; fi' EXIT
# A Monitor stopping its watch is a deliberate stop, not an instrument
# failure — announcing one at teardown is the cry-wolf that gets WATCH-ERROR
# ignored when it matters.
trap 'DONE=1; exit 0' TERM INT

POLL=""; PR=""; UNTIL=0; STATE_FILE=""; LIFETIME_M=115
while [ $# -gt 0 ]; do
  case "$1" in
    --poll) POLL="${2:-}"; shift 2 ;;
    --until-change) UNTIL=1; shift ;;
    --state) STATE_FILE="${2:-}"; [ -n "$STATE_FILE" ] || die "--state needs a file"; shift 2 ;;
    --lifetime-m) LIFETIME_M="${2:-}"; shift 2 ;;
    -h|--help) DONE=1; sed -n '2,14p' "$0"; exit 0 ;;
    -*) die "unknown flag: $1" ;;
    *) [ -z "$PR" ] || die "unexpected argument: $1"; PR="$1"; shift ;;
  esac
done
USAGE="usage: $ME [--poll SECONDS [--until-change] [--lifetime-m MIN]] [--state FILE] <pr-number>"
case "$PR" in ''|*[!0-9]*) die "$USAGE" ;; esac
# Base 10 forced: bash reads a leading zero as octal. Four digits keep the product far from a wrap.
case "$LIFETIME_M" in ''|*[!0-9]*|?????*) die "--lifetime-m takes whole minutes, at most 4 digits" ;; esac
LIFETIME_M=$((10#$LIFETIME_M))
if [ -n "$POLL" ]; then
  case "$POLL" in *[!0-9]*|0) die "--poll takes whole seconds" ;; esac
elif [ "$UNTIL" = 1 ]; then
  die "--until-change needs --poll"
fi
# Every CI check on the head, the same set aos-status.sh gates a merge on
# (four jobs of one run; ADR-0058, ADR-0063). The feed prints them joined,
# so a SUITES line fires when any of them moves.
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
. "$(dirname "${BASH_SOURCE[0]}")/lib/aos-env.sh"
. "$(aos_env_file "$SCRIPT_DIR")" || die "cannot read .aos-pr-skills.env"
CHECKS="${AOS_CI_CHECKS:-$AOS_CI_CHECKS_DEFAULT}"
CHECK_HELPER="$SCRIPT_DIR/lib/check-run-verdicts.sh"

command -v gh >/dev/null || bail "gh not on PATH"
command -v jq >/dev/null || bail "jq not on PATH"
REPO="$(gh repo view --json nameWithOwner --jq .nameWithOwner 2>/dev/null)" || REPO=""
[ -n "$REPO" ] || bail "cannot resolve the repo (run inside a checkout gh can see)"

# The tag scan is anchored to a line start — jq's `^` is STRING-start, so the
# `\n` alternative IS the anchor, and prose quoting a tag mid-sentence stays
# prose. An action nobody recognizes prints as itself: enumerate what you
# exclude, never what you admit, or the next action someone adds goes missing
# and looks exactly like a quiet PR.
TAGDEF='def tagof:
  [ (.body // "") | scan("(?:^|\\n)[ \\t]*<!-- @aos ([^\\n]*?)-->") ]
  | if length == 0 then null
    else ( .[0][0] // "" )
      | [ splits("[ \t]+") ] | map(select(index("=") != null))
      | map( index("=") as $i | { (.[0:$i]) : (.[$i+1:]) } ) | add
    end;
def tok: tostring | gsub("[^A-Za-z0-9_.@|:\\[\\]-]"; "_");
'

# State, head and labels only — the CI verdict is a SEPARATE read, on the
# sha's check runs (read_checks below), never this rollup: it carries only
# the check suites pull_request events created, so a workflow_dispatch
# re-read on the same sha never reaches it (#1428, same fix as aos-status.sh).
PR_JQ='"\(.state) \(.headRefOid // "none") \([.labels[]?.name | gsub("[[:space:]]"; "-")] | sort | join(","))"'

STATE=""; HEAD=""; LABELS=""; SUITES=""; SEEN=" "; NC=0; NR=0; BASELINE=1; LAST_ERR=""
# Lines printed past the baseline; `--until-change` exits on the first poll
# that moved it. Every emit below goes through `say`, so none is missed.
SAID=0
# shellcheck disable=SC2059 # the format is each caller's literal
say() { printf "$@"; SAID=$((SAID + 1)); }

# The cursor a re-arm resumes from: what the last poll saw, one field per
# line. Read with `read`, never sourced — it is data, not code.
RESUMED=0
load_state() {
  local key val owner="" have_head=0
  [ -r "$STATE_FILE" ] || die "--state $STATE_FILE is unreadable"
  while read -r key val; do
    case "$key" in
      pr) owner="$val" ;;
      head) HEAD="$val"; have_head=1 ;;
      labels) LABELS="$val" ;;
      suites) SUITES="$val" ;;
      seen) SEEN=" $val " ;;
    esac
  done <"$STATE_FILE"
  # A cursor missing its PR or head is a file this script did not finish
  # writing, or never wrote; resuming from it would fire on old news.
  case "$owner" in ''|*[!0-9]*) die "--state $STATE_FILE is unreadable" ;; esac
  [ "$owner" = "$PR" ] || die "--state $STATE_FILE is PR${owner}'s, not PR${PR}'s"
  [ "$have_head" = 1 ] || die "--state $STATE_FILE is unreadable"
  BASELINE=0; RESUMED=1
}
save_state() {
  [ -n "$STATE_FILE" ] || return 0
  printf 'pr %s\nhead %s\nlabels %s\nsuites %s\nseen %s\n' \
    "$PR" "$HEAD" "$LABELS" "$SUITES" "$SEEN" >"$STATE_FILE.tmp" \
    && mv -f "$STATE_FILE.tmp" "$STATE_FILE" \
    || say 'WATCH-ERROR PR%s cannot write --state %s\n' "$PR" "$STATE_FILE"
}

# A standing outage is announced ONCE and its recovery is announced too. Loud
# on every poll for an hour is how WATCH-ERROR stops being read, and unread is
# the same as silent — which is the failure this whole file is built against.
werr() {
  if [ "$LAST_ERR" != "$1" ]; then say 'WATCH-ERROR PR%s %s\n' "$PR" "$1"; fi
  LAST_ERR="$1"
}

read_pr() {
  local line
  line="$(gh pr view "$PR" --json state,headRefOid,labels --jq "$PR_JQ" 2>/dev/null)" || return 1
  # Guard the read TWICE, on status AND on emptiness: `gh` outside a repo exits
  # 1 having printed nothing, and a filter matching nothing exits 0 having
  # printed nothing too. Different failures, two branches.
  [ -n "$line" ] || return 1
  printf '%s\n' "$line"
}

# The sha's check runs, via the shared helper (#1428). No head yet (a PR with
# no runs at all) prints every named check ABSENT without a network read —
# the same answer the old rollup gave an empty array.
read_checks() {
  local sha="$1" out chk parts
  if [ -z "$sha" ] || [ "$sha" = "none" ]; then
    parts=""
    for chk in $CHECKS; do parts="${parts:+$parts,}$chk=ABSENT"; done
    printf '%s' "$parts"
    return 0
  fi
  # shellcheck disable=SC2086 # CHECKS is a deliberate space-separated word list
  out="$("$CHECK_HELPER" "$REPO" "$sha" $CHECKS 2>/dev/null)" || return 1
  printf '%s' "$out" | tr '\n' ',' | sed 's/,$//'
}

read_side() {   # $1 = C (issue comments) | R (pull-request reviews)
  local url
  if [ "$1" = C ]; then url="repos/$REPO/issues/$PR/comments?per_page=100"
  else url="repos/$REPO/pulls/$PR/reviews?per_page=100"; fi
  gh api "$url" --paginate --jq "$TAGDEF"'.[] | (tagof) as $t
      | "'"$1"' \(.id) \(($t.action // "untagged") | tok) \(($t.agent // "-") | tok)"' 2>/dev/null
}

# Runs in the CALLER's shell (a function call is not a subshell, and the
# here-document is not a pipe), so SEEN and the counters survive the loop.
emit_new() {
  local text="$1" kind id action agent key
  while read -r kind id action agent; do
    [ -n "${id:-}" ] || continue
    key="$kind$id"
    case "$SEEN" in *" $key "*) continue ;; esac
    SEEN="$SEEN$key "
    if [ "$kind" = C ]; then NC=$((NC + 1)); else NR=$((NR + 1)); fi
    if [ "$BASELINE" = 1 ]; then continue; fi
    if [ "$kind" = C ]; then
      say 'COMMENT PR%s id=%s action=%s agent=%s\n' "$PR" "$id" "$action" "$agent"
    else
      say 'REVIEW PR%s id=%s action=%s agent=%s\n' "$PR" "$id" "$action" "$agent"
    fi
  done <<EOF
$text
EOF
}

emit_labels() {  # $1 = new csv, $2 = old csv
  local l
  while read -r l; do
    [ -n "$l" ] || continue
    case ",$2," in *",$l,"*) : ;; *) say 'LABEL PR%s +%s\n' "$PR" "$l" ;; esac
  done <<EOF
$(printf '%s' "$1" | tr ',' '\n')
EOF
  while read -r l; do
    [ -n "$l" ] || continue
    case ",$1," in *",$l,"*) : ;; *) say 'LABEL PR%s -%s\n' "$PR" "$l" ;; esac
  done <<EOF
$(printf '%s' "$2" | tr ',' '\n')
EOF
}

poll_once() {
  local pr_line rest c_lines r_lines nstate nhead nlabels nsuites
  if ! pr_line="$(read_pr)"; then werr "cannot read the PR"; return 0; fi
  if ! c_lines="$(read_side C)"; then werr "cannot read comments"; return 0; fi
  if ! r_lines="$(read_side R)"; then werr "cannot read reviews"; return 0; fi

  nstate="${pr_line%% *}"; rest="${pr_line#* }"
  nhead="${rest%% *}";     nlabels="${rest#* }"

  if ! nsuites="$(read_checks "$nhead")"; then werr "cannot read check runs on $nhead"; return 0; fi
  if [ "$RESUMED" = 1 ]; then
    printf 'PR%s %s head=%s resumed from %s\n' "$PR" "$nstate" "$nhead" "$STATE_FILE"
    RESUMED=0
  fi
  if [ -n "$LAST_ERR" ]; then say 'WATCH-RECOVERED PR%s reads working again\n' "$PR"; LAST_ERR=""; fi

  if [ "$BASELINE" != 1 ] && [ "$nhead" != "$HEAD" ]; then
    say 'HEAD PR%s %s -> %s\n' "$PR" "$HEAD" "$nhead"
  fi
  emit_new "$c_lines"
  emit_new "$r_lines"
  if [ "$BASELINE" != 1 ] && [ "$nlabels" != "$LABELS" ]; then
    emit_labels "$nlabels" "$LABELS"
  fi
  if [ "$BASELINE" != 1 ] && [ "$nsuites" != "$SUITES" ]; then
    say 'SUITES PR%s %s -> %s\n' "$PR" "$SUITES" "$nsuites"
  fi
  if [ "$BASELINE" = 1 ]; then
    printf 'PR%s %s head=%s labels=%s suites=%s comments=%s reviews=%s\n' \
      "$PR" "$nstate" "$nhead" "${nlabels:-none}" "$nsuites" "$NC" "$NR"
    BASELINE=0
  fi
  STATE="$nstate"; HEAD="$nhead"; LABELS="$nlabels"; SUITES="$nsuites"
  save_state
  case "$STATE" in
    MERGED|CLOSED)
      printf 'PR%s %s head=%s final\n' "$PR" "$STATE" "$HEAD"
      DONE=1; exit 0 ;;
  esac
}

if [ -n "$STATE_FILE" ] && [ -f "$STATE_FILE" ]; then load_state; fi

if [ -z "$POLL" ]; then
  poll_once
  DONE=1
  exit 0
fi

while :; do
  poll_once
  if [ "$UNTIL" = 1 ] && [ "$SAID" -gt 0 ]; then DONE=1; exit 0; fi
  if [ $((SECONDS + POLL)) -ge $((LIFETIME_M * 60)) ]; then
    printf 'WATCH-END|rearm|state=%s\n' "${STATE_FILE:-none}"
    DONE=1; exit 0
  fi
  sleep "$POLL"
done
