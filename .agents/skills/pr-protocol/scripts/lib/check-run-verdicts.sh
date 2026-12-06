#!/usr/bin/env bash
# The one home for a per-check CI verdict: the sha's check runs, never the
# PR's rollup. `statusCheckRollup` carries only the check suites that
# pull_request events created — a workflow_dispatch re-read on the same sha
# never reaches it (measured on #1396 at e656a80e). `aos-status.sh`'s header
# has the full rationale (SKIPPED entries excluded, the STARTED-LAST entry
# decides, UNORDERED when more than one candidate has no usable started_at,
# ABSENT means no run yet); this script is the same read, shared so the jq
# has one copy instead of three (#1428). `aos-status.sh` keeps its own copy
# rather than call this one: it also needs `details_url` for RUNIDS, which
# this script does not carry — adopting it unchanged was never an option,
# separately from the live-merge-gate execution-risk argument.
#
#   usage: check-run-verdicts.sh <repo> <head-sha> [check-name ...]
#          no check names given: every distinct name found on the sha,
#          alphabetical
#
#   stdout: one "NAME=VERDICT" line per requested check, upcased
#   exit 0  the check-runs read and every check's jq resolved
#   exit 2  INSTRUMENT: the check-runs read itself failed — no answer, not
#           a verdict of ABSENT
set -euo pipefail

ME="check-run-verdicts.sh"
die() { printf '%s: %s\n' "$ME" "$*" >&2; exit 2; }

REPO="${1:?usage: $ME <repo> <head-sha> [check-name ...]}"
HEAD="${2:?usage: $ME <repo> <head-sha> [check-name ...]}"
shift 2

command -v gh >/dev/null || die "gh not on PATH"
command -v jq >/dev/null || die "jq not on PATH"

# gh's own stderr, not swallowed: `aos-status.sh` reports the first line of
# a failed read and this is the same read, so it gets the same diagnostic.
TD="$(mktemp -d "${TMPDIR:-/tmp}/check-run-verdicts.XXXXXX")" || die "mktemp failed"
trap 'rm -rf "$TD"' EXIT
gh api "repos/$REPO/commits/$HEAD/check-runs?per_page=100&filter=latest" \
   --paginate --jq '.check_runs[]' > "$TD/cr.ndjson" 2>"$TD/err" \
  || die "cannot read the check runs on $HEAD: $(head -n 1 "$TD/err")"
CR_JSON="$(jq -s '.' "$TD/cr.ndjson")" || die "check-run parse failed"

if [ "$#" -eq 0 ]; then
  # `set --`'s own exit status, not jq's — a run that isn't an object (a
  # malformed payload) fails `.name` indexing here even though the outer
  # `jq -s '.'` above already parsed it, and piping straight into `set --`
  # swallowed that rc. Capture it first.
  names_out="$(printf '%s' "$CR_JSON" | jq -r '[.[].name] | unique | .[]')" \
    || die "check-run name list failed"
  # shellcheck disable=SC2086 # word-splitting is the point: one name per word
  set -- $names_out
fi

for chk in "$@"; do
  v="$(printf '%s' "$CR_JSON" | jq -r --arg chk "$chk" '
    [ .[] | select((.name // "") == $chk and ((.conclusion // "") | ascii_upcase) != "SKIPPED") ] as $e
    | if ($e | length) == 0 then "ABSENT"
      else ($e | map(select((.started_at // "") == "")) | length) as $u
        | if ($e | length) > 1 and $u > 0 then "UNORDERED"
          else ($e | sort_by(.started_at // "") | last)
            | (((.conclusion // "") | select(. != "")) // .status // "ABSENT") | ascii_upcase
          end
      end' 2>/dev/null)" || die "check-run parse failed for $chk"
  printf '%s=%s\n' "$chk" "$v"
done
