#!/usr/bin/env bash
# The @aos protocol state of one PR, and whether it is ready for the merge
# batch. The ci-signoff label is NOT part of that answer: the merger adds it
# at landing time and runs the PR's one CI run there, so the
# queue predicate is the standing signoff tag plus a clean thread — the
# label and its green are the merger's own wait, read from the info rows.
#
#   usage: aos-status.sh <pr> [--exempt-head <sha>]
#   env:   AOS_CI_CHECKS  the CI checks that gate a merge, space-separated
#                         (default: .aos-pr-skills.env — the required jobs of
#                         one run; ADR-0058, ADR-0063)
#          AOS_STATUS_RETRY_SLEEPS  the waits, in seconds, between tries of the
#                         two CI run reads (default "2 5": three tries; #32)
#
#   exit 0  the read succeeded — the answer is on stdout, whatever the answer is
#   exit 2  INSTRUMENT: a read failed, so there is NO answer
#
#   HOLD: is one of three states — `standing agent=…` (a hold is live),
#   `cleared agent=… head=…` (the last hold-clear, kept after the hold ends),
#   or `none` (no hold was ever posted). "The round is over" is "not
#   `standing`": a watch matching `none` alone never fires after a clear.
#
# NOT-READY IS AN ANSWER; A FAILED READ IS NOT. They exit differently on
# purpose. `gh` 404s, a network hiccup and an empty rollup all look like "no
# verdict yet" if you let them, and a merge gate that mistakes a broken
# instrument for a quiet PR is the one that lets an unreviewed head land. Every
# test below runs INSIDE jq, so a non-zero exit means the fetch itself failed
# and nothing else — `grep -c` exiting 1 on zero matches never reaches here.
#
# BOTH CHANNELS, ALWAYS. A verdict may land as a PR comment or as a GitHub
# pull-request REVIEW, and which one is the reviewer's choice; `--json
# comments` does not return reviews. Reading one channel and calling it the
# thread is how a 4,713-byte BLOCKS verdict sat unseen. Both are paginated
# fully — a page-30 default silently drops the oldest half of a long thread.
set -euo pipefail

ME="aos-status.sh"
die() { printf '%s: %s\n' "$ME" "$*" >&2; exit 2; }
instrument() { printf 'INSTRUMENT %s: %s\n' "$ME" "$*" >&2; exit 2; }

PR=""; EXEMPT=""
while [ $# -gt 0 ]; do
  case "$1" in
    --exempt-head) EXEMPT="${2:-}"; [ -n "$EXEMPT" ] || die "--exempt-head needs a sha"; shift 2 ;;
    -*) die "unknown flag: $1" ;;
    *) [ -z "$PR" ] || die "usage: $ME <pr> [--exempt-head <sha>]"; PR="$1"; shift ;;
  esac
done
case "$PR" in ''|*[!0-9]*) printf '%s: usage: %s <pr> [--exempt-head <sha>]\n' "$ME" "$ME" >&2; exit 2 ;; esac
case "${EXEMPT:-0}" in *[!0-9a-f]*) die "--exempt-head must be a sha: $EXEMPT" ;; esac
. "$(dirname "${BASH_SOURCE[0]}")/lib/aos-env.sh"
. "$(aos_env_file "$(dirname "${BASH_SOURCE[0]}")")" || instrument "cannot read .aos-pr-skills.env"
CHECKS="${AOS_CI_CHECKS:-$AOS_CI_CHECKS_DEFAULT}"

command -v gh >/dev/null || instrument "gh not on PATH"
command -v jq >/dev/null || instrument "jq not on PATH"
REPO="$(gh repo view --json nameWithOwner --jq .nameWithOwner 2>/dev/null)" || REPO=""
[ -n "$REPO" ] || instrument "cannot resolve the repo"

TD="$(mktemp -d "${TMPDIR:-/tmp}/aos-status.XXXXXX")" || instrument "mktemp failed"
trap 'rm -rf "$TD"' EXIT

# ── the reads ────────────────────────────────────────────────────────────────
gh pr view "$PR" --json number,state,headRefOid,labels > "$TD/pr.json" 2>"$TD/err" \
  || instrument "cannot read PR $PR: $(head -n 1 "$TD/err")"
[ -s "$TD/pr.json" ] || instrument "PR $PR read came back empty"

# `--paginate --jq '.[]'` emits one compact object per line whatever the page
# count; `jq -s` makes the array. Never `echo "$json" | jq`: a body carrying
# prose arrives with real newlines inside a string literal and jq rejects it.
gh api "repos/$REPO/issues/$PR/comments?per_page=100" --paginate --jq '.[]' > "$TD/c.ndjson" 2>"$TD/err" \
  || instrument "cannot read comments on $PR: $(head -n 1 "$TD/err")"
gh api "repos/$REPO/pulls/$PR/reviews?per_page=100" --paginate --jq '.[]' > "$TD/r.ndjson" 2>"$TD/err" \
  || instrument "cannot read reviews on $PR: $(head -n 1 "$TD/err")"

jq -s '[ .[] | {id: .id, ts: (.created_at // ""), ch: "comment", user: (.user.login // "-"), body: (.body // "")} ]' \
   "$TD/c.ndjson" > "$TD/c.json" 2>"$TD/err" || instrument "comment parse failed: $(head -n 1 "$TD/err")"
jq -s '[ .[] | {id: .id, ts: (.submitted_at // .created_at // ""), ch: "review", user: (.user.login // "-"), body: (.body // "")} ]' \
   "$TD/r.ndjson" > "$TD/r.json" 2>"$TD/err" || instrument "review parse failed: $(head -n 1 "$TD/err")"
jq -s 'add' "$TD/c.json" "$TD/r.json" > "$TD/ev.json" 2>"$TD/err" \
  || instrument "event merge failed: $(head -n 1 "$TD/err")"

HEAD="$(jq -r '.headRefOid // ""' "$TD/pr.json")" || instrument "head parse failed"
[ -n "$HEAD" ] || instrument "PR $PR has no head oid"
STATE="$(jq -r '.state // "?"' "$TD/pr.json")"
LABELED="$(jq -r --arg l ci-signoff '[.labels[]?.name] | index($l) != null' "$TD/pr.json")"

# ── the CI checks, with the doctrine intact ──────────────────────────────────
#
# THE SHA'S CHECK RUNS, NEVER THE PR'S ROLLUP. `statusCheckRollup` carries only
# the check suites that pull_request events created; a workflow_dispatch run
# on the very same sha — the re-read that proves a landing red was a flake —
# is not in it. Measured on #1396 at e656a80e: the rollup held the red
# pull_request run and not the green workflow_dispatch run that followed it,
# so a signoff at an unchanged head had no route back to READY (#1408).
# `commits/<sha>/check-runs` lists every check run on the commit whatever
# event started it; `filter=latest` collapses a re-run job to its newest
# attempt. Paginated fully, like the thread.
#
# EVERY CHECK, AND ALL OF THEM GREEN. The run is four jobs on two providers
# (ADR-0058, ADR-0063) and each publishes its own check; the verdict below is SUCCESS
# only when every named check is, ABSENT only when every one is, and
# otherwise names the FIRST check that is not green — `sandbox ABSENT` beside
# a green `suites` is a run that lost a job, not a run in progress, and it
# refuses. Per check, the read is the one below.
#
# THE STARTED-LAST NON-SKIPPED ENTRY, never a count and never the list's own
# last. Every gate-declined event leaves a SKIPPED entry beside the real one, so
# a count reads a green head as failing forever; and the list is not
# start-ordered, so a bare `last` can hand back an older green while a newer run
# is red. UNORDERED is a real value: more than one candidate and at least one
# with no usable started_at means which ran last is not decidable, and no
# fallback constant is safe in both directions. An unconcluded run's conclusion
# is null, which is why the filter steps to `.status`. Values are upcased
# once here so the rows read the same whatever case the source uses.
# ABSENT means no run yet, NOT everything passed — CI starts when the merger
# labels the PR at landing, so a pre-batch ABSENT is the gate
# working, and ABSENT does not refuse below.
gh api "repos/$REPO/commits/$HEAD/check-runs?per_page=100&filter=latest" --paginate --jq '.check_runs[]' > "$TD/cr.ndjson" 2>"$TD/err" \
  || instrument "cannot read the check runs on $HEAD: $(head -n 1 "$TD/err")"
jq -s '.' "$TD/cr.ndjson" > "$TD/cr.json" 2>"$TD/err" || instrument "check-run parse failed: $(head -n 1 "$TD/err")"

PER=""          # "suites=SUCCESS runtime=SUCCESS sandbox=SUCCESS", for the SIGNOFF row
SUITES=""       # the combined verdict
RUNIDS=""       # the distinct workflow runs the concluded checks resolve to
n_checks=0; n_absent=0
for chk in $CHECKS; do
  n_checks=$((n_checks + 1))
  ROLL="$(jq -r --arg chk "$chk" '
    [ .[] | select((.name // "") == $chk and ((.conclusion // "") | ascii_upcase) != "SKIPPED") ] as $e
    | if ($e | length) == 0 then "ABSENT|"
      else ($e | map(select((.started_at // "") == "")) | length) as $u
        | if ($e | length) > 1 and $u > 0 then "UNORDERED|"
          else ($e | sort_by([.started_at // "", .id]) | last)
            | "\(((((.conclusion // "") | select(. != "")) // .status // "ABSENT") | ascii_upcase))|\(.details_url // "")"
          end
      end' "$TD/cr.json")" || instrument "check-run parse failed for $chk"
  v="${ROLL%%|*}"
  PER="${PER:+$PER }$chk=$v"
  case "$v" in
    ABSENT) n_absent=$((n_absent + 1)) ;;
    *) rid="$(printf '%s' "${ROLL#*|}" | grep -Eo '/actions/runs/[0-9]+' | grep -Eo '[0-9]+$' || true)"
       if [ -n "$rid" ]; then
         case " $RUNIDS " in *" $rid "*) : ;; *) RUNIDS="${RUNIDS:+$RUNIDS }$rid" ;; esac
       fi ;;
  esac
  [ "$v" = "SUCCESS" ] || [ -n "$SUITES" ] || SUITES="$chk $v"
done
# The check list splits on spaces, so a check named `typecheck + unit` reads
# as three absent checks, and its PR never lands. Name the real check: one
# whose spaced name is a run of words in the list.
if [ "$n_absent" -gt 0 ]; then
  { jq -r --arg checks " $CHECKS " '
    [ .[] | (.name // "") | strings | select(test(" "))
      | select(. as $n | $checks | contains(" " + $n + " ")) ]
    | unique | .[]' "$TD/cr.json" 2>/dev/null || true; } | while IFS= read -r spaced; do
    printf "%s: note: a check named '%s' exists; the check list splits on spaces, so rename it without spaces.\n" "$ME" "$spaced" >&2
  done
fi
if [ "$n_absent" = "$n_checks" ]; then SUITES="ABSENT"
elif [ -z "$SUITES" ]; then SUITES="SUCCESS"
fi

# A GREEN WITH ZERO JOBS IS NOT GREEN. A workflow whose every job was filtered
# out still concludes `success`, so the conclusion alone certifies nothing ran.
# `jobs.total_count > 0` is the assertion that the suite actually executed.
# Each check resolves its own run — the newest `suites` and the newest
# `sandbox` need not come from one event — so every run a check resolved to
# is read, and JOBS is the smallest count among them. Query runs by the FULL
# 40-char sha — a short sha returns an empty set, which reads as a real
# negative.
#
# A 5XX IS A RETRY, NOT AN ANSWER (#32). The two run reads below are single
# calls, and one 502 from the API stopped a merge batch on a green PR. Each
# read gets a try per wait in AOS_STATUS_RETRY_SLEEPS plus one. A 4xx is the
# request itself being wrong (a bad repo, no access, a run that is gone) and
# no retry changes it, so it stops at once. A 5xx, a network failure or an
# empty answer is tried again, and INSTRUMENT comes only when every try
# fails. Retries print nothing: pr-merge-land.sh reports the FIRST stderr
# line of an INSTRUMENT, so the INSTRUMENT line must stay first.
#
# gh_read runs inside `$(...)`, so the reason a read failed goes to a file:
# a variable set in that subshell never reaches the caller.
RETRY_SLEEPS="${AOS_STATUS_RETRY_SLEEPS-2 5}"
gh_read() {  # gh_read <api path> <jq filter>: the value on stdout; 1 when every try fails
  local out rc s tries=0 why=""
  : > "$TD/gh_read.why"
  for s in $RETRY_SLEEPS ""; do
    tries=$((tries + 1)); rc=0
    out="$(gh api "$1" --jq "$2" 2>"$TD/gh_read.err")" || rc=$?
    if [ "$rc" -eq 0 ] && [ -n "$out" ]; then printf '%s\n' "$out"; return 0; fi
    if [ "$rc" -ne 0 ]; then
      why="$(head -n 1 "$TD/gh_read.err")"
      if grep -qE 'HTTP 4[0-9]{2}' "$TD/gh_read.err"; then
        printf '%s; a 4xx, not retried' "$why" > "$TD/gh_read.why"; return 1
      fi
    else
      why="an empty answer"
    fi
    [ -n "$s" ] || break
    sleep "$s"
  done
  printf '%s after %s tries' "${why:-no detail}" "$tries" > "$TD/gh_read.why"
  return 1
}
gh_read_why() { cat "$TD/gh_read.why" 2>/dev/null || true; }

JOBS="n/a"
case "$SUITES" in
  ABSENT|*UNORDERED) : ;;
  *)
    if [ -z "$RUNIDS" ]; then
      RUNIDS="$(gh_read "repos/$REPO/actions/runs?head_sha=$HEAD&per_page=100" \
                 '[.workflow_runs[]?] | sort_by(.run_started_at // "") | last | .id // empty')" || RUNIDS=""
    fi
    [ -n "$RUNIDS" ] || instrument "the CI checks concluded $SUITES on $HEAD but no workflow run resolves — cannot certify it ran ($(gh_read_why))"
    for rid in $RUNIDS; do
      j="$(gh_read "repos/$REPO/actions/runs/$rid/jobs?per_page=1" '.total_count')" || j=""
      case "$j" in ''|*[!0-9]*) instrument "cannot read the job count of run $rid (${j:+not a number: $j}$(gh_read_why))" ;; esac
      if [ "$JOBS" = "n/a" ] || [ "$j" -lt "$JOBS" ]; then JOBS="$j"; fi
    done
    ;;
esac

# ── the protocol read ────────────────────────────────────────────────────────
#
# THE EXCLUDED SET IS ENUMERATED, NEVER THE ADMITTED ONE, on the read side: an
# action nobody here recognizes is REPORTED, not dropped. Anchor the admitted
# set instead and the next action someone adds goes silently missing, which
# looks exactly like a quiet PR. The tag scan is anchored to a line start
# (`(?:^|\n)` — jq's `^` is STRING-start, so the `\n` alternative IS the
# anchor): prose quoting a tag mid-sentence is prose, per pr-protocol.
JQ_TAG='
def tagof:
  [ (.body // "") | scan("(?:^|\\n)[ \\t]*<!-- @aos ([^\\n]*?)-->") ]
  | if length == 0 then null
    else ( .[0][0] // "" )
      | [ splits("[ \t]+") ] | map(select(index("=") != null))
      | map( index("=") as $i | { (.[0:$i]) : (.[$i+1:]) } ) | add
    end;
def known: ["assign","review-claim","review-release","round-start","verdict","finding",
            "finding-ack","hold","hold-clear","signoff","reopen","split-request"];
def events: [ .[] | . + {tag: tagof} ] | sort_by([.ts, (.id | tostring)]);

# A CLAIM AND A HOLD ARE LIVE PER SEAT, NEVER PER THREAD. Reading the newest
# take-or-null event whatever agent posted it let one seat null the standing
# state of another. A $take by agent A stands until a NULLING $null lands
# after it: one posted by A itself, one carrying `for=A`, or one posted by an
# agent that never took this PR at all and names no seat. The last arm is the
# recovery move pr-protocol gives the coordinator, which releases a dead
# agent under its own signature and never takes — `for=` is how it names the
# one seat it is recovering instead of clearing the thread.
def live($ev; $take; $null):
  ([ $ev[] | select(.tag.action == $take) | (.tag.agent // "") ] | unique) as $seats
  | [ $seats[] as $a
      | ([ $ev[] | select((.tag.agent // "") == $a and .tag.action == $take) ] | last) as $lt
      | select( [ $ev[]
                  | select(.tag.action == $null)
                  | select([.ts, (.id | tostring)] > [$lt.ts, ($lt.id | tostring)])
                  | (.tag["for"] // "") as $f
                  | (.tag.agent // "") as $na
                  | select( if $f != "" then $f == $a
                            else ($na == $a or ($seats | index($na)) == null) end ) ] | length == 0 )
      | $lt ];
'

UNKNOWN="$(jq -r "$JQ_TAG"'
  events | [ .[] | select(.tag != null) | select((.tag.action // "") | IN(known[]) | not)
             | "\(.id)=\(.tag.action // "‹no action›")" ] | join(" ")' "$TD/ev.json")" \
  || instrument "tag scan failed"
[ -z "$UNKNOWN" ] || printf '%s: WARN unrecognized @aos action(s): %s\n' "$ME" "$UNKNOWN" >&2

jq -r "$JQ_TAG"'
  # THE FIRST VISIBLE LINE, MATCHED AGAINST THE VOCABULARY — never "the first
  # bold word anywhere in the body". pr-protocol puts the verdict on that
  # line, and a reviewer qualifies it there as a matter of course
  # (`**BLOCKS on ITEM 3 ONLY** — and on its CLASS`). A scan for a one-word
  # bold span skips such an opening and takes the next single-word span it
  # finds further down, which is how a BLOCKS whose body names what would make
  # it an LGTM reported LGTM to the merge gate.
  #
  # The @aos tag is an HTML comment: it renders as nothing, so it is skipped
  # rather than counted as the first line. Trailing punctuation is INSIDE the
  # markers as often as outside — `**LGTM.**` is a verdict, and reading it as
  # no verdict at all is how a reviewed PR read unreviewed to every later
  # agent.
  #
  # An opening this cannot match is UNPARSED, never a word borrowed from
  # further down: per the header of this file, a reader that cannot tell says
  # so rather than reassuring.
  def verdict_word:
    ( [ (.body // "") | splits("\n")
        | sub("^[ \t]+"; "") | sub("[ \t]+$"; "")
        | select(length > 0)
        | select(test("^<!--.*-->$") | not) ] | (.[0] // "") )
    | (capture("^\\*{0,2}(?<w>NON-BLOCKING|BLOCKS|LGTM)\\b") | .w) // "UNPARSED";

  events as $ev
  | [ $ev[] | select(.tag != null and (.tag.action != null)) ] as $t

  | ([ $t[] | select(.tag.action == "verdict") ] | last)            as $verdict
  | [ $t[] | select(.tag.action == "finding") ]                     as $findings
  | [ $t[] | select(.tag.action == "finding-ack") ]                 as $acks
  | live($t; "hold"; "hold-clear")                                  as $holds
  | ([ $t[] | select(.tag.action == "hold-clear") ] | last)         as $lastclear
  | ([ $t[] | select(.tag.action == "signoff") ] | last)            as $signoff
  | ([ $t[] | select(.tag.action == "reopen") ] | last)             as $reopen

  | live($t; "review-claim"; "review-release")                      as $claims

  # An ack by ANY agent other than the finder clears — one ack, no per-agent
  # re-certification. A self-ack alone is ignored: a finder cannot clear a
  # finding it raised itself. But a self-signed finding is exactly the shape
  # a nested subagent forge-post refusal leaves (pr-review-owner,
  # "owner-signed finding") — no OTHER agent can ever post the ack in that
  # case, so a self-ack clears when a later verdict by a DIFFERENT signature
  # stands at the current head: that verdict is the independent read the
  # self-ack alone could not supply.
  | ( [ $findings[]
        | . as $f
        | ( [ $acks[]
              | select(
                  ((.tag.agent // "") != ($f.tag.agent // ""))
                  or
                  ( $verdict != null
                    and (($verdict.tag.agent // "") != ($f.tag.agent // ""))
                    and (($verdict.tag.head // "") == $head) )
                )
              | ((.tag.ids // "") | split(",")[]) ] ) as $clearing
        | select( ($clearing | index($f.id | tostring)) == null ) ] ) as $open
  | ( [ $open[].id ] ) as $openids
  | ( [ $findings[] | . as $f | select( ($openids | index($f.id)) == null ) ] ) as $cleared

  | ( if $signoff == null then null
      elif $reopen != null and $reopen.ts > $signoff.ts then null
      else $signoff end ) as $so
  # ACTIVITY IS A PROTOCOL ACT, NOT ANY COMMENT. An untagged comment is
  # "prose for humans, not a protocol act" (pr-protocol), and nothing in this
  # predicate reads one — so counting it as blocking activity refuses a merge
  # over something no rule here has an opinion about. Measured on #1250: a
  # note explaining a dropped CI event read as post-signoff activity on a PR
  # whose every substantive row was clean, and clearing it cost a re-signoff
  # on a head that had not moved. They are surfaced in NOTES instead, for the
  # merger to judge — which is the call the merger is there to make.
  #
  # The review-release is MANDATED to follow the signoff, so counting it as
  # activity would deadlock every PR (round-2 fixture: signoff alone = READY
  # yes, signoff + release = READY no). Bookkeeping is exempt; anything else
  # tagged still refuses.
  #
  # A FINDING-ACK AT THE SIGNED HEAD IS BOOKKEEPING TOO (#45). It answers a
  # finding with no new commit, and the findings arm above already reads what
  # it clears. Counting it as activity made the owner re-sign the same head.
  # An ack that names another head still refuses, and so does a new finding:
  # the signer never read it.
  | ( [ $ev[] | select($so != null and .ts > $so.ts)
            | select(.tag != null)
            | select((.tag.action // "") != "review-release")
            | select(((.tag.action // "") == "finding-ack"
                      and (.tag.head // "") != ""
                      and (.tag.head // "") == ($so.tag.head // "")) | not) ] | first )   as $after
  | ( [ $ev[] | select($so != null and .ts > $so.ts)
            | select(.tag == null) ] )                                      as $notes

  # THE SIGNOFF-HEAD EXEMPTION, AND ITS ONE CALLER. The bring-forward the
  # merger runs (`gh pr update-branch`) moves the head to a merge commit the
  # signoff cannot name, so the staleness test refuses a shape pr-protocol
  # explicitly covers. `--exempt-head <sha>` says "this sha counts as current
  # too", and the ONLY caller that may pass it is one that has already PROVEN
  # the shape on the forge: the signoff head is the first parent of the
  # current head and its second parent is on main (pr-merge-land.sh step 3).
  # It moves nothing else. Every other arm of the chain below runs exactly as
  # it would have, which is the whole point — the head test is the one
  # condition that caller can prove and this predicate cannot, and
  # short-circuiting the chain on it hid every arm after it.
  | ( if $so == null then "-"
      elif ($so.tag.head // "") == $head then "CURRENT"
      elif $exempt != "" and ($so.tag.head // "") == $exempt then "CURRENT"
      else "STALE" end ) as $sostate

  | ( if   $signoff == null                       then "signoff tag absent"
      elif $so == null                            then "reopened after signoff (\($reopen.id))"
      elif $sostate != "CURRENT"                  then "signoff head \($signoff.tag.head // "none") is not the current head — pushed since signoff (a bring-forward merge is the one exception: prove the parent shape, then re-read with --exempt-head)"
      elif ($suites != "SUCCESS" and $suites != "ABSENT") then "ci check \($suites)"
      elif ($suites == "SUCCESS" and ($jobs | tonumber? // 0) <= 0) then "ci run reported \($jobs) jobs"
      elif ($open | length) > 0                   then "open findings \($openids | map(tostring) | join(","))"
      elif ($holds | length) > 0                  then "hold standing (\([ $holds[] | .tag.agent // "?" ] | join(", ")))"
      elif $after != null                         then "activity since signoff (\($after.ch) \($after.id))"
      else "" end ) as $why

  | "HEAD: \($head) \($state)",
    "VERDICT: " + (if $verdict == null then "none"
                   else "\($verdict|verdict_word) agent=\($verdict.tag.agent // "?") head=\($verdict.tag.head // "none") "
                        + (if ($verdict.tag.head // "") == $head then "CURRENT" else "STALE" end)
                        + " (\($verdict.ch) \($verdict.id))" end),
    "FINDINGS: open=" + (if ($open|length) == 0 then "none" else ($openids | map(tostring) | join(",")) end)
                      + " acked=" + (if ($cleared|length) == 0 then "none" else ([$cleared[].id] | map(tostring) | join(",")) end),
    "CLAIM: " + (if ($claims | length) == 0 then "none"
                 else ([ $claims[] | "agent=\(.tag.agent // "?") (\(.ch) \(.id))" ] | join(" | ")) end),
    "HOLD: " + (if ($holds | length) > 0
                then ([ $holds[] | "standing agent=\(.tag.agent // "?") (\(.id))" ] | join(" | "))
                elif $lastclear != null
                then "cleared agent=\($lastclear.tag.agent // "?") head=\($lastclear.tag.head // "none") (\($lastclear.id))"
                else "none" end),
    # Author and first line ride along, because an id alone is not something
    # a merger can judge — the row exists to hand them the call, not a fetch.
    "NOTES: " + (if ($notes | length) == 0 then "none"
                 else "\($notes|length) untagged comment(s) since signoff — judge before merging: "
                      + ([ $notes[] | "\(.ch) \(.id) by \(.user // "-"): \((.body | split("\n") | map(select(test("\\S"))) | (first // "")) | .[0:90])" ] | join(" | ")) end),
    "SIGNOFF: label=" + (if $labeled == "true" then "yes" else "no" end)
             + " tag=" + (if $signoff == null then "none" else "\($signoff.id)" end)
             + " head=" + (if $signoff == null then "-" else ($signoff.tag.head // "none") end)
             + " state=" + $sostate
             + (if $so == null and $signoff != null then " REOPENED" else "" end)
             + " ci=\($suites) checks=[\($checks)] jobs=\($jobs)",
    "READY: " + (if $why == "" then "yes" else "no \($why)" end)
  ' --arg head "$HEAD" --arg state "$STATE" --arg labeled "$LABELED" --arg exempt "$EXEMPT" \
    --arg suites "$SUITES" --arg checks "$PER" --arg jobs "$JOBS" "$TD/ev.json" \
  || instrument "protocol parse failed"
