#!/usr/bin/env bash
# The failed steps of the newest run on a head that a REQUIRED check failed
# in — the one surface that says whether a red ever tested the code.
#
#   usage: failed-steps.sh <owner/repo> <sha>
#   env:   AOS_CI_CHECKS  the required checks (default: .aos-pr-skills.env)
#
#   exit 0  RUN: <run id> then one STEP: <name> per failed step of a failed
#           required job
#   exit 1  no run on the sha failed a required job, or it names no failed step
#   exit 2  a read failed
#
# Only required jobs count: the informational `macos` job fails in the same
# workflow, and its `Run ...` step would read as a suite verdict, or its run
# would win the newest-first sort and hand the caller a job to re-run that
# gates nothing.
#
# A step is named, never classified: the caller decides what a name means
# (pr-merge-land.sh: a name starting `Run ` ran a suite). Query by the FULL
# sha — a short one returns an empty set that reads as "no failed run".
set -uo pipefail

REPO="${1:?usage: failed-steps.sh <owner/repo> <sha>}"
SHA="${2:?usage: failed-steps.sh <owner/repo> <sha>}"
case "$SHA" in *[!0-9a-f]*|'') printf 'failed-steps.sh: not a sha: %s\n' "$SHA" >&2; exit 2 ;; esac

. "$(dirname "${BASH_SOURCE[0]}")/aos-env.sh"
. "$(aos_env_file "$(dirname "${BASH_SOURCE[0]}")")" \
  || { printf 'failed-steps.sh: cannot read .aos-pr-skills.env\n' >&2; exit 2; }
CHECKS="${AOS_CI_CHECKS:-$AOS_CI_CHECKS_DEFAULT}"
REQ="$(printf '%s\n' $CHECKS | jq -R . | jq -sc .)" \
  || { printf 'failed-steps.sh: cannot encode the check set\n' >&2; exit 2; }

# gh's stderr stays out of the data: a gh can print a hint there on success. It is read only on a failure.
ERR="$(mktemp "${TMPDIR:-/tmp}/failed-steps.XXXXXX")" || { printf 'failed-steps.sh: mktemp failed\n' >&2; exit 2; }
trap 'rm -f "$ERR"' EXIT

RUNS="$(gh api "repos/$REPO/actions/runs?head_sha=$SHA&per_page=100" \
        --jq '[.workflow_runs[] | select(.conclusion == "failure")] | sort_by(.run_started_at // "") | reverse | .[].id' 2>"$ERR")" \
  || { printf 'failed-steps.sh: cannot list the runs on %s: %s\n' "$SHA" "$(head -n 1 "$ERR")" >&2; exit 2; }

# Newest first; the first run a required job failed in decides, and its
# failed steps are the answer even when there are none to name.
for RUN in $RUNS; do
  case "$RUN" in *[!0-9]*) exit 1 ;; esac
  JOBS="$(gh api "repos/$REPO/actions/runs/$RUN/jobs?per_page=100" \
           --jq ".jobs[] | select(.conclusion == \"failure\" and (.name as \$n | $REQ | index(\$n) != null)) | {s: [.steps[] | select(.conclusion == \"failure\") | .name]} | @json" 2>"$ERR")" \
    || { printf 'failed-steps.sh: cannot read the jobs of run %s: %s\n' "$RUN" "$(head -n 1 "$ERR")" >&2; exit 2; }
  [ -n "$JOBS" ] || continue
  STEPS="$(printf '%s\n' "$JOBS" | jq -r '.s[]')"
  [ -n "$STEPS" ] || exit 1
  break
done
[ -n "${STEPS:-}" ] || exit 1

printf 'RUN: %s\n' "$RUN"
printf '%s\n' "$STEPS" | sed '/^$/d; s/^/STEP: /'
