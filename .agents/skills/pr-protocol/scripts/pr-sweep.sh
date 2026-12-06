#!/usr/bin/env bash
# pr-sweep.sh [--poll <sec> [--lifetime-m <min>]] [--label <name>] [--pr <n>]...
# The pr-coordinator's single tick/monitor feed.
#
# One line per open PR, pipe-delimited, stable field order:
#   PR|<n>|<FLAG>|head_age_m=..|ready=..|signoff=..|suites=..|last_comment_m=..|hold=..|findings=..
#
# `findings=` is the open finding ids, comma-joined, or `none` — so a BLOCKS
# verdict is visible on the tick that carries it rather than on whatever flag
# happens to make the seat run aos-status by hand. Whether a finding is still
# open is aos-status's answer (`FINDINGS: open=`), never re-derived here.
#
# FLAG precedence, first match wins:
#   CONFLICT   signed off (the signoff tag or the ci-signoff label) and GitHub
#              reads the PR as CONFLICTING with its base: the merge would STOP.
#              GitHub's UNKNOWN (not computed yet) never counts
#   READY      batchable per aos-status.sh (queried only when a
#              signoff TAG stands — the cheap screen; the ci-signoff label
#              comes with the signoff or at landing, by the repo's merge policy)
#   HELD       READY, but labeled `held`: the director holds its merge
#   RED        ci-signoff present and the head's check rollup failed/errored —
#              the review owner reopens a red at signoff, the merger one at landing
#   TIMEOUT    a standing hold older than $AOS_TIMEOUT_HOLD minutes, or a
#              standing review-claim older than $AOS_TIMEOUT_CLAIM (45/60).
#              A claim and a hold both stand per SEAT — only its own agent,
#              the seat a `for=` names, or an agent that never took this PR
#              and names none (the coordinator recovering a dead one), nulls
#              it — and an `action=round-start` by the seat holding a claim
#              restarts the clock, so a round in flight is not a dead agent.
#              So does any newer tagged act by the coordinator (`skill=
#              pr-coordinator`) that names no `for=` or names that seat: a
#              hold kept for its ruling, or a seat it resumed by message, is
#              live.
#   REOPENED   ci-signoff was present on the previous tick and is gone now
#   SPLIT-ASK  action=split-request among the five newest comments, with no
#              tagged act by the coordinator (`skill=pr-coordinator`) after it:
#              the coordinator's ruling clears the flag
#   QUESTION   the newest comment is untagged prose carrying a `?` and is older
#              than $AOS_TIMEOUT_QUESTION minutes (15) — a seat or the owner
#              asked on the thread, and nobody has acted since
#   RESOLVED   the standing signoff was invalidated by a reopen naming a
#              conflict with main (the wire token in pr-protocol/SKILL.md, "Rules that stop a merge"; whatever
#              the PR's real base — a posted comment is immutable, so this
#              phrase does not change per base), and the implementer has
#              since posted hold-clear — a RESOLUTION VERIFY is due, never a
#              fresh round
#   REVIEW     not a draft, unsigned, no ci-signoff, no standing review-claim
#              — the PR is waiting for a review owner to be dispatched
#   NOSTART    a draft older than $AOS_TIMEOUT_NOSTART minutes (45) that
#              still holds only its opener commit (one commit, no changed
#              file): its implementer never started
#   WIP        draft
#   QUIET      none of the above
#
# PRIMARY|DIRTY|… : the primary checkout holds uncommitted files or is off main.
# PRIMARY|NODE_MODULES|… : its node_modules links point into a worktree (#62;
# only with AOS_PRIMARY_LINK_CHECK). primary-dirty.sh prints these lines before
# the PR lines. Report them; never clean them (pr-protocol SKILL.md, "The
# primary checkout"). --poll prints them when they change, and `PRIMARY|CLEAN`
# once the primary is clean again.
#
# --label <name>: only PRs carrying that label — a board lane's coordinator
# passes `lane:<x>` so it never routes another lane's PRs. Pair it with its
# own AOS_SWEEP_STATE: --poll prints only what changed since the state file's
# last write, so two monitors on one file swallow each other's changes.
#
# --pr <n>, repeatable: only these PRs. A coordinator that lands one issue
# passes its own PRs so it never routes anyone else's. With --label, a PR must
# match both. A named PR the sweep does not show (merged, closed, older than
# the newest AOS_SWEEP_MAX_PRS, or without the --label) prints
# `WATCH-ERROR pr-not-in-sweep:<n>`
# on every tick: silence would read as QUIET. The default state file then
# carries the numbers, so it never overwrites the full sweep's baseline.
#
# --poll <sec>: loop until --lifetime-m, emitting only lines whose MATERIAL state changed
# since the previous tick (ages alone never count as a change — a monitor
# consumes this and unchanged means silence). Instrument failures print
# `WATCH-ERROR <reason>` on STDOUT, because stderr never reaches a monitor.
# AOS_SWEEP_TICKS=<n> (tests): stop after n ticks, with no sleep after the last.
#
# --lifetime-m <min> (default 115; 4 digits at most): --poll ends on its own before the next tick would
# pass <min> minutes, under the harness's 2 h kill. Its last line is
# `WATCH-END|rearm|state=<file>`, exit 0: run the same command again.
#
# Protocol: ../references/tags.md (tag grammar), ../references/lifecycle.md (coordinator sweep).
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
AOS_STATUS="${AOS_STATUS_SH:-$SCRIPT_DIR/aos-status.sh}"
PRIMARY_DIRTY="${AOS_PRIMARY_DIRTY_SH:-$SCRIPT_DIR/primary-dirty.sh}"
GH_ERR="$(mktemp "${TMPDIR:-/tmp}/pr-sweep-gh.XXXXXX")" || { echo "WATCH-ERROR mktemp-failed"; exit 2; }
trap 'rm -f "$GH_ERR"' EXIT
# The required checks, from their one home: the suites column reads these and
# nothing else, so the informational `macos` check never turns a landing PR RED.
. "$(dirname "${BASH_SOURCE[0]}")/lib/aos-env.sh"
. "$(aos_env_file "$SCRIPT_DIR")"
CHECKS="${AOS_CI_CHECKS:-$AOS_CI_CHECKS_DEFAULT}"

POLL=0
LIFETIME_M=115
LABEL=""
PRS="[]"
while [ $# -gt 0 ]; do
  case "$1" in
    --label) LABEL="${2:-}"; [ -n "$LABEL" ] || { echo "WATCH-ERROR --label-needs-a-name"; exit 2; }; shift 2 ;;
    --pr) case "${2:-}" in ''|*[!0-9]*) echo "WATCH-ERROR --pr-needs-a-number"; exit 2 ;; esac
          PRS="$(printf '%s' "$PRS" | jq -c --argjson n "$2" '. + [$n]')"; shift 2 ;;
    --poll) POLL="${2:-300}"; shift 2 ;;
    --poll=*) POLL="${1#--poll=}"; shift ;;
    # Base 10 forced: bash reads a leading zero as octal. Four digits keep the product far from a wrap.
    --lifetime-m) case "${2:-}" in ''|*[!0-9]*|?????*) echo "WATCH-ERROR --lifetime-m-needs-minutes"; exit 2 ;; esac
                  LIFETIME_M=$((10#$2)); shift 2 ;;
    # The whole header block, derived: a line range goes stale the next time
    # the header grows and ends the help mid-sentence.
    -h|--help) awk 'NR == 1 { next } /^#/ { print; next } { exit }' "${BASH_SOURCE[0]}"; exit 0 ;;
    *) echo "WATCH-ERROR unknown-argument:$1"; exit 2 ;;
  esac
done

TIMEOUT_HOLD="${AOS_TIMEOUT_HOLD:-45}"
# A full-rigor round runs 30-60 minutes, so a 30-minute claim limit flagged
# every live owner and the flag stopped meaning "dead agent" at all.
TIMEOUT_CLAIM="${AOS_TIMEOUT_CLAIM:-60}"
TIMEOUT_QUESTION="${AOS_TIMEOUT_QUESTION:-15}"
TIMEOUT_NOSTART="${AOS_TIMEOUT_NOSTART:-45}"
MAX_PRS="${AOS_SWEEP_MAX_PRS:-50}"
# The comment window the query below asks for. The two must agree: a window
# that came back FULL cannot say a thread carries no finding, and that is what
# makes the sweep ask the predicate instead of answering from the screen.
COMMENT_WINDOW=40

err() { echo "WATCH-ERROR $*"; }

REPO="${GH_REPO:-}"
if [ -z "$REPO" ]; then
  REPO="$(gh repo view --json nameWithOwner --jq .nameWithOwner 2>/dev/null || true)"
fi
if [ -z "$REPO" ]; then
  err "cannot-resolve-repo (gh repo view failed; set GH_REPO)"
  exit 2
fi
OWNER="${REPO%%/*}"
NAME="${REPO##*/}"

SUFFIX=""
[ "$PRS" = "[]" ] || SUFFIX="-pr$(printf '%s' "$PRS" | jq -r 'map(tostring) | join("-")')"
STATE="${AOS_SWEEP_STATE:-${TMPDIR:-/tmp}/aos-sweep-$(printf '%s' "$REPO" | tr -c 'A-Za-z0-9' '-')$SUFFIX.state}"
mkdir -p "$(dirname -- "$STATE")" 2>/dev/null || true
touch "$STATE" 2>/dev/null || { err "state-file-unwritable:$STATE"; exit 2; }

read -r -d '' GQL <<'GRAPHQL' || true
query($owner:String!,$repo:String!,$n:Int!) {
  repository(owner:$owner,name:$repo) {
    pullRequests(states:OPEN, first:$n, orderBy:{field:UPDATED_AT,direction:DESC}) {
      nodes {
        number
        isDraft
        mergeable
        createdAt
        changedFiles
        labels(first:20){nodes{name}}
        commits(last:1){totalCount nodes{commit{oid committedDate statusCheckRollup{contexts(first:100){totalCount nodes{... on CheckRun{name conclusion status startedAt}}}}}}}
        comments(last:40){nodes{createdAt body}}   # COMMENT_WINDOW
      }
    }
  }
}
GRAPHQL

# Emits one TSV row per PR:
# number draft signoff suites head_age lastc_age hold_age claim_age split head_oid lastc_iso
# signed nfindings ncomments resolved question held nostart conflicting
read -r -d '' JQ <<'JQPROG' || true
def act:
  ((.body // "") | split("\n")
   | map(select(test("^[ \\t]*<!-- @aos ")))
   | map(capture("action=(?<a>[A-Za-z][A-Za-z-]*)").a)
   | .[0]) // "";
# The seat that posted the act, read off the same tag line `act` reads. A
# claim belongs to an agent, so nothing here may answer "is a claim live"
# without it.
def who:
  ((.body // "") | split("\n")
   | map(select(test("^[ \\t]*<!-- @aos ")))
   | map(capture("agent=(?<g>[^ \\t]+)").g)
   | .[0]) // "";
# The seat a recovery act names, where it names one. Absent, a release or a
# clear by an agent that never took this PR nulls every standing one.
def whofor:
  ((.body // "") | split("\n")
   | map(select(test("^[ \\t]*<!-- @aos ")))
   | map(capture("for=(?<f>[^ \\t]+)").f)
   | .[0]) // "";
def skill:
  ((.body // "") | split("\n")
   | map(select(test("^[ \\t]*<!-- @aos ")))
   | map(capture("skill=(?<s>[^ \\t]+)").s)
   | .[0]) // "";
# The newest tagged coordinator act that speaks to `$seat` — naming no seat,
# or naming it with `for=`. null when there is none.
def coord($ev; $seat):
  [$ev[] | select(.a != "" and .s == "pr-coordinator" and (.f == "" or .f == $seat)) | .t] | max;
# The suites column: GitHub's rollup semantics over the REQUIRED checks only.
# Per name, the started-last non-skipped run (the aos-status.sh read); a name
# whose every run skipped counts as the rollup counts a skip, green. More than
# one run with one lacking a start time cannot be ordered: `unknown`, as
# aos-status calls it UNORDERED. A failure elsewhere still wins over unknown.
def suites($c; $checks):
  [ ($c.statusCheckRollup.contexts.nodes // [])[]
    | select(.name != null and ((.name as $n | $checks | index($n)) != null)) ] as $e
  | if $c.statusCheckRollup != null
       and (($c.statusCheckRollup.contexts.totalCount // null) as $t
            | $t == null or $t > (($c.statusCheckRollup.contexts.nodes // []) | length))
    then "unknown"   # the page came back short of the total: a run may be unread
    elif ($e | length) == 0 then "none"
    else [ $checks[] as $n
           | [ $e[] | select(.name == $n and ((.conclusion // "") | ascii_upcase) != "SKIPPED") ]
           | if length == 0 then "success"
             elif length > 1 and ([ .[] | select((.startedAt // "") == "") ] | length) > 0 then "unknown"
             else (sort_by(.startedAt // "") | last)
               | if .conclusion == null or .conclusion == "" then "pending"
                 elif ((.conclusion | ascii_upcase) | IN("SUCCESS", "NEUTRAL")) then "success"
                 else "failure" end
             end ] as $v
      | if ($v | index("failure")) != null then "failure"
        elif ($v | index("unknown")) != null then "unknown"
        elif ($v | index("pending")) != null then "pending"
        else "success" end
    end;
def mins($iso): if $iso == null then -1 else ((now - ($iso|fromdateiso8601)) / 60 | floor) end;

# A claim and a hold are live PER SEAT. One ends on a nulling act: by the same
# agent, one carrying `for=` that names it, or one by an agent that never took
# this PR and names nobody — the coordinator recovering a dead seat under its
# own signature. Same rule as the merge predicate's; they must not drift.
def live($ev; $take; $null):
  ([$ev[] | select(.a == $take) | .g] | unique) as $seats
  | [ $seats[] as $s
      | ([$ev[] | select(.g == $s and .a == $take)] | last)                as $lt
      | select( [ $ev[] | select(.a == $null) | select(.i > $lt.i)
                  | .g as $na | .f as $for
                  | select( if $for != "" then $for == $s
                            else ($na == $s or ($seats | index($na)) == null) end ) ] | length == 0 )
      | $lt ];

.data.repository.pullRequests.nodes[]
| select($label == "" or (([.labels.nodes[].name] | index($label)) != null))
| select($prs == [] or (.number as $n | $prs | index($n)) != null)
| . as $p
| (([$p.labels.nodes[].name] | index("ci-signoff")) != null)              as $signoff
| (($p.commits.nodes[0].commit) // {})                                    as $c
| ([$p.comments.nodes[]
    | {t: .createdAt, a: act, g: who, f: whofor,
       k: ((.body // "") | test("conflicts with main"; "i")),
       s: skill,
       q: ((.body // "") | test("\\?"))}]
   | to_entries | map(.value + {i: .key}))                                as $cs
| (($cs | .[-1] | .t) // null)                                            as $lastc
| (live($cs; "hold"; "hold-clear"))                                       as $holds
| (live($cs; "review-claim"; "review-release"))                           as $live
| ([$cs[] | select(.a == "round-start")])                                 as $rs
| ([$cs[] | select(.a == "signoff" or .a == "reopen")] | .[-1])            as $sg
| ([$cs[] | select(.a == "reopen")] | .[-1])                              as $ro
| ([$cs[] | select(.a == "hold-clear")] | .[-1])                          as $hc
| ([$cs[] | select(.a == "finding" or .a == "finding-ack")] | length)      as $nf
| [ $p.number,
    ($p.isDraft | tostring),
    ($signoff | tostring),
    suites($c; $checks),
    mins($c.committedDate // null),
    mins($lastc),
    (if ($holds | length) == 0 then -1
     else ([$holds[] | coord($cs; .g) as $co
             | [mins(.t)] + (if $co == null then [] else [mins($co)] end) | min] | max) end),
    (if ($live | length) == 0 then -1
     else ([ $live[] | . as $c
             | ([$c.t, coord($cs; $c.g)] + [$rs[] | select(.g == $c.g) | .t]) | map(select(. != null) | mins(.)) | min ] | min) end),
    (([$cs[] | select(.a == "split-request")] | .[-1]) as $sr
     | ($sr != null and $sr.i >= (($cs | length) - 5)
        and ([$cs[] | select(.i > $sr.i and .a != "" and .s == "pr-coordinator")] | length) == 0)
     | tostring),
    ($c.oid // "-"),
    ($lastc // "-"),
    (if ($sg != null and $sg.a == "signoff") then "true" else "false" end),
    $nf,
    ($cs | length),
    (if ($sg != null and $sg.a == "reopen") and ($ro != null and $ro.k)
        and ($hc != null and $hc.i > $ro.i) then "true" else "false" end),
    ((($cs | .[-1]) // {}) | (.a == "" and .q == true) | tostring),
    (([$p.labels.nodes[].name] | index("held")) != null | tostring),
    ($p.isDraft and (($p.commits.totalCount // 0) <= 1) and (($p.changedFiles // 0) == 0)
     and mins($p.createdAt // null) >= $nostart | tostring),
    ($p.mergeable == "CONFLICTING" | tostring) ]
| @tsv
JQPROG

dash() { [ "$1" -lt 0 ] 2>/dev/null && printf '%s' '-' || printf '%s' "$1"; }

# The primary checkout's line (primary-dirty.sh): every tick, before the forge read, so a failed read still shows it.
primary_tick() {
  local line rc=0 prev=""
  line="$("$PRIMARY_DIRTY" 2>/dev/null)" || rc=$?
  case "$rc" in
    0) line="" ;;
    1) ;;
    *) line="WATCH-ERROR primary-dirty-failed rc=$rc ${line:-}" ;;
  esac
  if [ "$POLL" -eq 0 ]; then
    [ -z "$line" ] || printf '%s\n' "$line"
    return 0
  fi
  [ -r "$STATE.primary" ] && prev="$(cat "$STATE.primary")"
  [ "$line" = "$prev" ] && return 0
  if [ -n "$line" ]; then printf '%s\n' "$line"; else printf 'PRIMARY|CLEAN\n'; fi
  printf '%s' "$line" > "$STATE.primary"
}

tick() {
  local raw rc=0
  primary_tick
  # gh's stderr stays out of the JSON: a gh can print a hint there on success. It is read only on a failure.
  raw="$(gh api graphql -F "owner=$OWNER" -F "repo=$NAME" -F "n=$MAX_PRS" \
          -f query="$GQL" 2>"$GH_ERR")" || rc=$?
  if [ "$rc" -ne 0 ]; then
    err "gh-api-graphql-failed rc=$rc $(tr '\n' ' ' <"$GH_ERR" | cut -c1-200)"
    return 1
  fi

  local rows
  rows="$(printf '%s' "$raw" | jq -r --arg label "$LABEL" --argjson prs "$PRS" --argjson nostart "$TIMEOUT_NOSTART" --argjson checks "$(printf '%s\n' $CHECKS | jq -R . | jq -sc .)" "$JQ" 2>&1)" || {
    err "jq-parse-failed $(printf '%s' "$rows" | tr '\n' ' ' | cut -c1-200)"
    return 1
  }

  local want
  for want in $(printf '%s' "$PRS" | jq -r '.[]'); do
    printf '%s\n' "$rows" | cut -f1 | grep -qx "$want" || err "pr-not-in-sweep:$want"
  done

  local status_missing=0
  [ -x "$AOS_STATUS" ] || status_missing=1

  local newstate="" status_needed=0
  local n draft signoff suites headage lastage holdage claimage split oid lastc signed nfind ncom resolved question held nostart
  local conflicting
  while IFS=$'\t' read -r n draft signoff suites headage lastage holdage claimage split oid lastc signed nfind ncom \
      resolved question held nostart conflicting; do
    [ -n "${n:-}" ] || continue

    # ready: only ask the predicate's owner about PRs the cheap screen passed.
    # The screen is the signoff TAG, not the label — the label may come with
    # the signoff or at landing (docs/agents/pr-merge.md).
    #
    # findings comes off the SAME read, so the screen widens rather than the
    # tick asking twice. A window carrying no finding comment has no open
    # finding to report and costs nothing; a window that came back full cannot
    # claim that, so it asks. READY stays the signoff tag's answer alone — a
    # PR asked about for its findings is not a PR the cheap screen passed.
    local ready="-" findings="none" ready_rc=0 sout=""
    local want_status=0
    if [ "$signed" = "true" ] || [ "$nfind" -gt 0 ] || [ "$ncom" -ge "$COMMENT_WINDOW" ]; then
      want_status=1
    fi
    if [ "$want_status" -eq 1 ]; then
      status_needed=1
      if [ "$status_missing" -eq 1 ]; then
        ready="err"; findings="err"
      else
        sout="$("$AOS_STATUS" "$n" 2>&1)" || ready_rc=$?
        if [ "$ready_rc" -ne 0 ]; then
          ready="err"; findings="err"
        else
          if printf '%s\n' "$sout" | grep -Eq '^READY: yes$'; then
            ready="yes"
          else
            ready="no"
          fi
          # An absent row is a broken read, never a quiet `none` — the one
          # direction this column must not fail in.
          findings="$(printf '%s\n' "$sout" | sed -n 's/^FINDINGS: open=\([^ ]*\).*/\1/p' | head -n 1)"
          [ -n "$findings" ] || findings="err"
        fi
      fi
      [ "$signed" = "true" ] || ready="-"
    fi

    local prev_signoff="" prev_sig=""
    prev_signoff="$(awk -F'\t' -v p="$n" '$1==p{print $2}' "$STATE" 2>/dev/null || true)"
    prev_sig="$(awk -F'\t' -v p="$n" '$1==p{print $3}' "$STATE" 2>/dev/null || true)"

    local flag
    if [ "$conflicting" = "true" ] && { [ "$signed" = "true" ] || [ "$signoff" = "true" ]; }; then
      flag="CONFLICT"
    elif [ "$ready" = "yes" ] && [ "$held" = "true" ]; then
      flag="HELD"
    elif [ "$ready" = "yes" ]; then
      flag="READY"
    elif [ "$signoff" = "true" ] && { [ "$suites" = "failure" ] || [ "$suites" = "error" ]; }; then
      flag="RED"
    elif { [ "$holdage" -ge 0 ] && [ "$holdage" -gt "$TIMEOUT_HOLD" ]; } \
      || { [ "$claimage" -ge 0 ] && [ "$claimage" -gt "$TIMEOUT_CLAIM" ]; }; then
      flag="TIMEOUT"
    elif [ "$prev_signoff" = "true" ] && [ "$signoff" = "false" ]; then
      flag="REOPENED"
    elif [ "$split" = "true" ]; then
      flag="SPLIT-ASK"
    elif [ "$resolved" = "true" ]; then
      flag="RESOLVED"
    elif [ "$draft" != "true" ] && [ "$signoff" != "true" ] && [ "$signed" != "true" ] \
      && [ "$claimage" -lt 0 ]; then
      flag="REVIEW"
    # A question stays the newest comment until someone posts, so it ranks
    # below every flag that dispatches a seat.
    elif [ "$question" = "true" ] && [ "$lastage" -gt "$TIMEOUT_QUESTION" ]; then
      flag="QUESTION"
    elif [ "$nostart" = "true" ]; then
      flag="NOSTART"
    elif [ "$draft" = "true" ]; then
      flag="WIP"
    else
      flag="QUIET"
    fi

    local holdfield="none"
    [ "$holdage" -ge 0 ] && holdfield="$holdage"

    local line
    line="PR|$n|$flag|head_age_m=$(dash "$headage")|ready=$ready|signoff=$signoff|suites=$suites|last_comment_m=$(dash "$lastage")|hold=$holdfield|findings=$findings"

    # Material signature: everything except the ages that tick up on their own.
    # A TIMEOUT crossing still shows, because the flag is part of it.
    local sig="$flag;$ready;$findings;$signoff;$suites;$oid;$lastc;$([ "$holdage" -ge 0 ] && echo h || echo -);$([ "$claimage" -ge 0 ] && echo c || echo -);$split"

    if [ "$POLL" -eq 0 ] || [ "$sig" != "$prev_sig" ]; then
      printf '%s\n' "$line"
    fi
    newstate="$newstate$n	$signoff	$sig
"
  done <<< "$rows"

  if [ "$status_missing" -eq 1 ] && [ "$status_needed" -eq 1 ]; then
    err "aos-status-unavailable:$AOS_STATUS (READY undecidable; ready=err)"
  fi

  printf '%s' "$newstate" > "$STATE"
  return 0
}

if [ "$POLL" -eq 0 ]; then
  tick
else
  TICKS="${AOS_SWEEP_TICKS:-0}"
  case "$TICKS" in ''|*[!0-9]*) echo "WATCH-ERROR AOS_SWEEP_TICKS-needs-a-number"; exit 2 ;; esac
  n=0
  while :; do
    tick || true
    n=$((n + 1))
    [ "$TICKS" -gt 0 ] && [ "$n" -ge "$TICKS" ] && break
    if [ $((SECONDS + POLL)) -ge $((LIFETIME_M * 60)) ]; then
      printf 'WATCH-END|rearm|state=%s\n' "$STATE"
      break
    fi
    sleep "$POLL"
  done
fi
