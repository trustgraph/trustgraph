# shellcheck shell=bash
# pr-merge-land.sh step 5, the ONE CI run: the `ci-signoff` label, the wait
# for the push's own run, and the check loop. Sourced by pr-merge-land.sh,
# never run by itself (#31). The "why" of each arm is in the header of
# pr-merge-land.sh, step 5.
#
# ENTRY: `ci_wait_green <head>` labels <head> and returns only when every
# check is SUCCESS with jobs on it. Every other end is the caller's
# `stop` or `instrument`, which exit the script.
#
# CALLER GLOBALS this file reads (set by pr-merge-land.sh before step 5):
#   PR REPO TD HERE STATUS LABEL SUITE_STEP   the PR, forge and instruments
#   POLL POLL_SLEEP SETTLE                    the poll accounting
#   PUSH_RUN_WAIT LABEL_OFF_WAIT LABEL_EVENT_WAIT ABSENT_WAIT CI_TIMEOUT
#   PUSHED                                    step 2 moved the head
#   NOTED                                     notes already printed (read and set)
# and the caller's functions note, stop, instrument, post, reopened.
# GLOBALS IT SETS: LABEL_ON and LABEL_AT (finish() reads LABEL_ON and calls
# label_off), CI JOBS CHEAD CHECKS_ROW (ci_read), RED_RUN SETUP_STEPS
# (setup_red).

label_on()  {
  gh pr edit "$PR" --add-label "$LABEL" >/dev/null 2>"$TD/err" || instrument "cannot add the label: $(head -n 1 "$TD/err")"
  # A minute early: the local clock and the forge's need not agree, and a run
  # counted as new by mistake only waits longer, never decides anything.
  LABEL_ON=1; LABEL_AT="$(date -u -d "@$(( $(date +%s) - 60 ))" +%Y-%m-%dT%H:%M:%SZ 2>/dev/null \
    || date -u -r "$(( $(date +%s) - 60 ))" +%Y-%m-%dT%H:%M:%SZ)"
}
label_off() { LABEL_ON=""; gh pr edit "$PR" --remove-label "$LABEL" >/dev/null 2>"$TD/err" || note "WARN: could not remove the label: $(head -n 1 "$TD/err")"; }
label_gone() {  # the forge agrees the label is off; non-zero on a broken read too
  local ls
  ls="$(gh pr view "$PR" --json labels --jq '[.labels[].name] | join(" ")' 2>"$TD/err")" || return 1
  case " $ls " in *" $LABEL "*) return 1 ;; esac
}
label_retoggle() {  # remove, WATCH IT GO, add again — the repair for a run that never ran
  # The watch is the point. `labeled` fires on a transition, so a re-add the
  # forge processes while the removal is still settling is not a transition
  # and fires nothing — which is the same PR sitting on a head with no run,
  # arrived at by the repair for it.
  local waited=0
  label_off
  until label_gone; do
    if [ "$waited" -ge "$LABEL_OFF_WAIT" ]; then
      note "WARN: the forge still shows $LABEL after ${waited}s — adding it again"
      break
    fi
    sleep "$SETTLE"; waited=$((waited + 2))
  done
  label_on
}
wait_for_push_run() {  # wait_for_push_run <head> — the push's own run must EXIST first
  # NOTHING HERE DECIDES ANYTHING, so nothing here refuses. A broken count and
  # an expired bound both proceed to the label: the wait buys the ordering
  # that keeps the concurrency group from canceling the run that matters, and
  # when it loses, the cancellation arm below repairs it.
  local waited=0 n
  while :; do
    n="$(gh api "repos/$REPO/actions/runs?head_sha=$1&per_page=1" --jq '.total_count' 2>"$TD/err")" || n=""
    case "$n" in
      ''|*[!0-9]*) note "WARN: cannot count the runs on $1 ($(head -n 1 "$TD/err")) — labeling now"; return 0 ;;
    esac
    [ "$n" -eq 0 ] || { note "the push's own run exists on $1 after ${waited}s"; return 0; }
    if [ "$waited" -ge "$PUSH_RUN_WAIT" ]; then
      note "WARN: no run on $1 after ${waited}s — labeling anyway"
      return 0
    fi
    sleep "$POLL_SLEEP"; waited=$((waited + POLL))
  done
}
setup_red() {  # setup_red <head> — 0 when every failed step of every failed job is a setup step; sets RED_RUN, SETUP_STEPS
  # A RED THAT RAN NO SUITE IS NOT A VERDICT. `lib/failed-steps.sh` names
  # the failed steps of the newest run a required job failed in; every arm
  # that cannot answer returns 1 — an unreadable run, no failed step named,
  # or any step whose name says a suite ran — and the caller reopens on 1
  # exactly as it would
  # have without this read.
  local s
  "$HERE/lib/failed-steps.sh" "$REPO" "$1" >"$TD/steps" 2>"$TD/err" \
    || { note "no failed step to read on $1 ($(head -n 1 "$TD/err" 2>/dev/null)) — red is a verdict"; return 1; }
  RED_RUN="$(sed -n 's/^RUN: //p' "$TD/steps" | head -n 1)"
  case "$RED_RUN" in ''|*[!0-9]*) note "failed-steps read named no run — red is a verdict"; return 1 ;; esac
  SETUP_STEPS=""
  while IFS= read -r s; do
    [ -n "$s" ] || continue
    case "$s" in
      "$SUITE_STEP"*)
        # `Run owner/action@ref` is an unnamed `uses:` step, a download.
        if ! printf '%s' "${s#"$SUITE_STEP"}" | grep -Eq '^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+@'; then
          note "failed step '$s' ran a suite — the red is a verdict"; return 1
        fi ;;
    esac
    SETUP_STEPS="${SETUP_STEPS:+$SETUP_STEPS; }$s"
  done < <(sed -n 's/^STEP: //p' "$TD/steps")
  [ -n "$SETUP_STEPS" ] || return 1
  return 0
}
run_arrived() {  # run_arrived <head> — 0 when a run created since the label went on has not completed
  # THE EVENT ARRIVED, ITS CHECKS HAVE NOT. Under an Actions delay the run sits
  # queued with no check entries, so the checks read ABSENT. Re-firing then
  # removes the label that run's jobs check, and they skip. A broken read says
  # no: the label wait is bounded either way.
  local n
  n="$(gh api "repos/$REPO/actions/runs?head_sha=$1&per_page=100" \
        --jq "[.workflow_runs[] | select(.status != \"completed\" and .created_at >= \"$LABEL_AT\")] | length" \
        2>/dev/null)" || return 1
  case "$n" in ''|*[!0-9]*|0) return 1 ;; esac
}
run_unfinished() {  # run_unfinished <head> — 0 when a run on the head has not completed or cannot be read
  # A job can conclude `failure` while a sibling job keeps the run open, and
  # failed-steps.sh and --log-failed both answer only for a completed run: read
  # then, the red has no step to name and reads as a verdict with no reason.
  # A broken read says yes: the wait is bounded and ends in INSTRUMENT, where a
  # reopen on a red nobody could read would post a verdict with no reason.
  local n
  n="$(gh api "repos/$REPO/actions/runs?head_sha=$1&per_page=100" \
        --jq '[.workflow_runs[] | select(.status != "completed")] | length' 2>/dev/null)" || return 0
  case "$n" in ''|*[!0-9]*) return 0 ;; 0) return 1 ;; esac
}
failing_line() {  # failing_line <run> — the first failed test line of the run's log, timestamp stripped
  local l
  l="$(gh run view "$1" --log-failed 2>/dev/null | sed -n -E 's/^.*[0-9]Z ((FAILED|ERROR) .*)$/\1/p' | head -n 1)"
  # No `|| return` on the pipeline: `head` exits on the first match, `sed` then
  # takes SIGPIPE, and pipefail reports 141 for a read that did answer.
  [ -n "$l" ] && printf '%s' "${l:0:300}"
}
red_steps() {  # red_steps <head> — every failed step of the red, "; "-joined
  # The check names only the job: a suite verdict there hides a second red
  # step in the same job, and a merger quoting the check alone reports one.
  # Read again here, never from setup_red's file, which predates any re-run.
  "$HERE/lib/failed-steps.sh" "$REPO" "$1" >"$TD/redsteps" 2>/dev/null || return 0
  sed -n 's/^STEP: //p' "$TD/redsteps" | paste -sd ';' - | sed 's/;/; /g'
}
ci_read() {  # sets CI, JOBS, CHEAD from aos-status's SIGNOFF row; INSTRUMENT on a broken read
  "$STATUS" "$PR" >"$TD/ci" 2>"$TD/ci.err"; local s=$?
  # aos-status's notes (a check name with spaces) say why a check stays
  # ABSENT; print each one once, since this read repeats.
  local note
  while IFS= read -r note; do
    case "$NOTED" in *"$note"*) : ;; *) NOTED="$NOTED$note"$'\n'; printf '        %s\n' "$note" ;; esac
  done < <(grep ': note: ' "$TD/ci.err" || true)
  [ "$s" -ne 2 ] || instrument "aos-status.sh could not read the checks: $(head -n 1 "$TD/ci.err")"
  # THE THIRD SITE OF THE SAME SHAPE. An absent or reshaped HEAD row leaves
  # this empty, and the comparison below then reported a broken read as "the
  # head moved ... a push since the bring-forward" — a refusal ABOUT THE PR
  # that never happened. Same for a missing jobs= : `jobs=` unread is not
  # `jobs=0`. Both are broken reads and say so.
  CHEAD="$(sed -n 's/^HEAD: \([0-9a-f]*\) .*/\1/p' "$TD/ci" | head -n 1)"
  CI="$(sed -n 's/^SIGNOFF: .* ci=\(.*\) checks=\[.*/\1/p' "$TD/ci" | head -n 1)"
  JOBS="$(sed -n 's/^SIGNOFF: .* jobs=\([^ ]*\).*/\1/p' "$TD/ci" | head -n 1)"
  CHECKS_ROW="$(sed -n 's/^SIGNOFF: .* checks=\[\([^]]*\)\].*/\1/p' "$TD/ci" | head -n 1)"
  [ -n "$CHEAD" ] || instrument "aos-status printed no HEAD row to check the CI head against"
  [ -n "$CI" ] || instrument "aos-status printed no ci= verdict"
  [ -n "$JOBS" ] || instrument "aos-status printed no jobs= count"
  # A partial ABSENT masks whatever stands beside it; the first check that is
  # neither green nor absent is the verdict to route on instead.
  case "$CI" in
    *" ABSENT")
      local c
      for c in $CHECKS_ROW; do
        case "${c#*=}" in SUCCESS|ABSENT|"$c") ;; *) CI="${c%%=*} ${c#*=}"; break ;; esac
      done ;;
  esac
}

ci_wait_green() {  # ci_wait_green <head> — label <head>, wait until every check is SUCCESS with jobs
  local h="$1"
  # Only when step 2 pushed: `already up-to-date` fired no event, so no run will
  # ever appear on this head and the wait would spend its whole bound proving it.
  [ -z "$PUSHED" ] || wait_for_push_run "$h"
  label_on
  local refired="" retoggled="" reran="" arrived="" elapsed=0 absent_for=0 canceled_for=0 STEPS FAILING posted
  while :; do
    sleep "$POLL_SLEEP"; elapsed=$((elapsed + POLL))
    ci_read
    [ "$CHEAD" = "$h" ] || stop "the head moved to $CHEAD while waiting on CI for $h — a push since the bring-forward"
    case "$CI" in
      SUCCESS)
        case "$JOBS" in n/a|0|*[!0-9]*) stop "every check SUCCESS but the run reports jobs=$JOBS — a zero-job success is not a run" ;; esac
        note "every check SUCCESS on $h with jobs=$JOBS after ${elapsed}s"; break ;;
      ABSENT)
        canceled_for=0
        if run_arrived "$h"; then
          # The label's run exists and waits in the forge's queue: keep the
          # label on and wait for its checks. CI_TIMEOUT bounds this.
          [ -n "$arrived" ] || note "a run on $h newer than the label has not started its checks — the event arrived; waiting"
          arrived=1; absent_for=0
        else
          # No run yet. The label wait bounds this, not CI_TIMEOUT, which counts
          # from the run's arrival.
          elapsed=$((elapsed - POLL))
          absent_for=$((absent_for + POLL))
          if [ "$absent_for" -ge "$LABEL_EVENT_WAIT" ]; then
            if [ -z "$refired" ]; then
              note "no run on $h ${absent_for}s after labeling — labeled event dropped; re-firing the label once"
              label_retoggle; refired=1; absent_for=0
            else
              instrument "no CI run on $h ${absent_for}s after re-firing the label. The cause can be an Actions delay. To recover: add $LABEL by hand and leave it on, wait for a non-skipped run on $h to finish green, then run again with --resume"
            fi
          fi
        fi ;;
      *" IN_PROGRESS"|*" QUEUED"|*" PENDING"|*" WAITING"|*" REQUESTED")
        absent_for=0; canceled_for=0 ;;
      *" ABSENT")
        # Every other check is green: the run lost a job. Same once-only repair
        # as a cancellation, and the same exit when it does not take.
        canceled_for=$((canceled_for + POLL))
        if [ "$canceled_for" -ge "$ABSENT_WAIT" ]; then
          if [ -z "$retoggled" ]; then
            note "the checks on $h read $CI beside green ones — a lost job is no verdict; re-firing the label once"
            label_retoggle; retoggled=1; absent_for=0; canceled_for=0
          else
            instrument "the checks on $h still report $CI after re-firing the label — no verdict; report that head and stop"
          fi
        fi ;;
      *UNORDERED*)
        instrument "which run on $h is newest is not decidable ($CI)" ;;
      *CANCELLED*)
        # The forge spells this conclusion with two `l`s.
        #
        # A canceled run is a run that was STOPPED — it never returned a verdict
        # on the code, and there is no sibling that did: the check reads the
        # started-last non-skipped entry, so a run that produced one would have
        # won the sort and this arm would not be here. The repair is the toggle,
        # once. The grace after it is not optional — the re-fired run's own
        # check entries take seconds to appear, and until they do the head still
        # reads the cancellation the toggle was firing at.
        canceled_for=$((canceled_for + POLL))
        if [ -z "$retoggled" ]; then
          note "the checks on $h read $CI — a stopped run is no verdict; re-firing the label once"
          label_retoggle; retoggled=1; absent_for=0; canceled_for=0
        elif [ "$canceled_for" -ge "$ABSENT_WAIT" ]; then
          # NOT A REOPEN, for the reason this whole arm exists: a stopped run
          # returned no verdict, so there is nothing to reopen AGAINST — and the
          # tag is what nulls a standing signoff, whatever sentence it carries.
          # The twin case, a run still absent after the re-fire, exits the same
          # way and posts nothing.
          instrument "the checks on $h still report $CI after re-firing the label — no verdict; report that head and stop"
        fi ;;
      *)
        if run_unfinished "$h"; then
          note "a required check is red on $h ($CI) but its run is in progress — waiting"
          absent_for=0; canceled_for=0
          [ "$elapsed" -lt "$CI_TIMEOUT" ] || instrument "CI on $h still $CI after ${CI_TIMEOUT}s"
          continue
        fi
        if [ -z "$reran" ] && setup_red "$h"; then
          note "the red on $h is a setup step, no suite ran ($SETUP_STEPS) — re-running failed job(s) of run $RED_RUN once"
          gh run rerun "$RED_RUN" --failed >/dev/null 2>"$TD/err" \
            || instrument "cannot re-run the failed job(s) of run $RED_RUN: $(head -n 1 "$TD/err")"
          reran=1; absent_for=0; canceled_for=0
          continue
        fi
        label_off
        STEPS="$(red_steps "$h")"
        FAILING=""; [ -z "${RED_RUN:-}" ] || FAILING="$(failing_line "$RED_RUN")"
        post reopen "CI red at landing: $CI on $h${STEPS:+, failed steps: $STEPS}${FAILING:+ ($FAILING)} — label removed; the fix round and re-signoff route through the sweep" --head "$h"; posted=$?
        stop "CI red on $h: $CI${STEPS:+, failed steps: $STEPS}; label removed, $(reopened $posted)" ;;
    esac
    [ "$elapsed" -lt "$CI_TIMEOUT" ] || instrument "CI on $h still $CI after ${CI_TIMEOUT}s"
  done
}
