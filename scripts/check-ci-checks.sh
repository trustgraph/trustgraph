#!/usr/bin/env bash
# The PR fleet waits on the checks AOS_CI_CHECKS_DEFAULT in .aos-pr-skills.env
# names. This check fails CI when that list and the check names ci.yml makes
# differ, so renaming, adding or removing a job means updating the list too.
#
# A job's check name is its `name:` (its id when it has none), with each
# `${{ matrix.<key> }}` expanded over the key's inline list, e.g.
# `test-${{ matrix.os }}` and `os: [ubuntu-latest, macos-latest]` make
# test-ubuntu-latest and test-macos-latest. A matrix this cannot expand
# (include, exclude, a list that is not inline, a matrix job with no name)
# is an error, never a guess.
#
#   usage: scripts/check-ci-checks.sh [<workflow> [<env-file>]]
#
# Exit 0 when the names match; 1 when they differ; 2 when a file cannot be
# read or parsed: no jobs, no AOS_CI_CHECKS_DEFAULT line, a matrix this cannot
# expand, or a name with an unclosed quote.
#
# Tests: scripts/test/test_check_ci_checks.sh.
set -euo pipefail
cd "$(dirname "$0")/.."

workflow=${1:-.github/workflows/ci.yml}
env_file=${2:-.aos-pr-skills.env}

# Jobs that run in CI but are not required to merge, so they stay out of the
# list: `coverage` is informational (docs/agents/testing.md, "Full suite and
# merge gates"). Each must still be a ci.yml check, so renaming one fails too.
informational="coverage"

die() { echo "error: $*" >&2; exit 2; }

[ -r "$workflow" ] || die "cannot read $workflow"
[ -r "$env_file" ] || die "cannot read $env_file"

# One check name per line, from the workflow's jobs block.
ci_names=$(awk -v q="'" '
  function indent(s) { match(s, /^ */); return RLENGTH }
  function trim(s) { gsub(/^[ \t]+|[ \t]+$/, "", s); return s }
  function unquote(s) {
    s = trim(s)
    if (length(s) >= 2 && (substr(s, 1, 1) == "\"" || substr(s, 1, 1) == q) && substr(s, length(s), 1) == substr(s, 1, 1))
      s = substr(s, 2, length(s) - 2)
    return s
  }
  # A `name:` value: the text inside its quotes, or unquoted with any
  # trailing ` # comment` dropped.
  function scalar(s,   c, rest) {
    s = trim(s); c = substr(s, 1, 1)
    if (c == "\"" || c == q) {
      rest = substr(s, 2)
      if (!index(rest, c)) fail("unclosed quote in `" s "`")
      s = substr(rest, 1, index(rest, c) - 1)
      rest = trim(substr(rest, index(rest, c) + 1))
      if (rest != "" && rest !~ /^#/) fail("text after the quoted value `" s "`")
      return s
    }
    sub(/[ \t]+#.*$/, "", s)
    return trim(s)
  }
  function fail(msg) { print "error: " FILENAME ":" FNR ": " msg > "/dev/stderr"; bad = 1; exit 2 }
  function flush(   n, names, count, i, j, k, key, ref, vals, nv, done, out, outc) {
    if (job == "") return
    n = (name != "") ? name : job
    if (name == "" && has_matrix) fail("matrix job `" job "` has no name: give it one")
    count = 1; names[1] = n
    done = 0
    while (!done) {
      done = 1; outc = 0
      for (i = 1; i <= count; i++) {
        if (match(names[i], /\$\{\{ *matrix\.[A-Za-z0-9_-]+ *\}\}/)) {
          done = 0
          ref = substr(names[i], RSTART, RLENGTH)
          key = ref; sub(/^\$\{\{ *matrix\./, "", key); sub(/ *\}\}$/, "", key)
          if (!(key in matrix)) fail("job `" job "`: matrix." key " has no inline list")
          nv = split(matrix[key], vals, ",")
          for (j = 1; j <= nv; j++) {
            outc++
            out[outc] = substr(names[i], 1, RSTART - 1) unquote(vals[j]) substr(names[i], RSTART + RLENGTH)
          }
        } else {
          outc++; out[outc] = names[i]
        }
      }
      count = outc
      for (k = 1; k <= count; k++) names[k] = out[k]
    }
    for (i = 1; i <= count; i++) {
      if (names[i] ~ /\$\{\{/) fail("job `" job "`: cannot expand its name `" n "`")
      print names[i]
    }
    job = ""
  }
  # A key line may end in a ` # comment`; the comment is dropped.
  /^jobs:([ \t]+#.*)?[ \t]*$/ { in_jobs = 1; next }
  !in_jobs { next }
  /^[ \t]*(#.*)?$/ { next }
  /^[^ ]/ { flush(); in_jobs = 0; next }
  /^  [A-Za-z0-9_-]+:([ \t]+#.*)?[ \t]*$/ {
    flush()
    job = $0; sub(/^  /, "", job); sub(/:.*$/, "", job)
    name = ""; has_matrix = 0; in_matrix = 0; split("", matrix)
    next
  }
  /^    name:/ { name = $0; sub(/^    name:/, "", name); name = scalar(name); next }
  in_matrix && indent($0) <= matrix_indent { in_matrix = 0 }
  in_matrix && indent($0) == matrix_indent + 2 {
    entry = trim($0)
    key = entry; sub(/:.*/, "", key)
    if (key == "include" || key == "exclude") fail("job `" job "`: matrix " key " is not supported")
    if (entry !~ /^[A-Za-z0-9_-]+:[ \t]*\[.*\][ \t]*(#.*)?$/) fail("job `" job "`: matrix." key " is not an inline list")
    vals = entry; sub(/^[^[]*\[/, "", vals); sub(/\][^]]*$/, "", vals)
    matrix[key] = vals
    next
  }
  /^ +matrix:([ \t]+#.*)?[ \t]*$/ { has_matrix = 1; in_matrix = 1; matrix_indent = indent($0); next }
  /^ +matrix:/ { fail("job `" job "`: the matrix is not a block of inline lists") }
  END { if (!bad) flush() }
' "$workflow") || exit 2
[ -n "$ci_names" ] || die "no jobs found in $workflow"

listed=$(sed -n 's/^AOS_CI_CHECKS_DEFAULT="\(.*\)"$/\1/p' "$env_file" | tr -s ' ' '\n' | sed '/^$/d')
[ -n "$listed" ] || die "no AOS_CI_CHECKS_DEFAULT=\"...\" line in $env_file"

status=0
dupes=$(printf '%s\n' "$ci_names" | sort | uniq -d)
if [ -n "$dupes" ]; then
  echo "error: $workflow makes a check name more than once: ${dupes//$'\n'/ }" >&2
  status=1
fi
dupes=$(printf '%s\n' "$listed" | sort | uniq -d)
if [ -n "$dupes" ]; then
  echo "error: AOS_CI_CHECKS_DEFAULT names a check more than once: ${dupes//$'\n'/ }" >&2
  status=1
fi

required=$ci_names
for name in $informational; do
  if ! printf '%s\n' "$ci_names" | grep -qxF "$name"; then
    echo "error: informational check \`$name\` is not a job in $workflow (update this script)" >&2
    status=1
  fi
  if printf '%s\n' "$listed" | grep -qxF "$name"; then
    echo "error: \`$name\` is informational: take it out of AOS_CI_CHECKS_DEFAULT ($env_file)" >&2
    status=1
  fi
  required=$(printf '%s\n' "$required" | grep -vxF "$name" || true)
  listed=$(printf '%s\n' "$listed" | grep -vxF "$name" || true)
done

missing=$(comm -23 <(printf '%s\n' "$required" | sort -u) <(printf '%s\n' "$listed" | sort -u))
extra=$(comm -13 <(printf '%s\n' "$required" | sort -u) <(printf '%s\n' "$listed" | sort -u))
# One name per line: a name with a space stays whole.
while IFS= read -r name; do
  [ -n "$name" ] || continue
  echo "error: \`$name\` is a check in $workflow but not in AOS_CI_CHECKS_DEFAULT ($env_file)" >&2
  status=1
done <<<"$missing"
while IFS= read -r name; do
  [ -n "$name" ] || continue
  echo "error: \`$name\` is in AOS_CI_CHECKS_DEFAULT ($env_file) but no job in $workflow makes it" >&2
  status=1
done <<<"$extra"

if [ "$status" -eq 0 ]; then
  echo "AOS_CI_CHECKS_DEFAULT matches the $(printf '%s\n' "$listed" | wc -l | tr -d ' ') required checks in $workflow (informational: $informational)"
fi
exit "$status"
