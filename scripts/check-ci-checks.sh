#!/usr/bin/env bash
# The PR fleet waits on the checks AOS_CI_CHECKS_DEFAULT in .aos-pr-skills.env
# names. This check fails CI when that list and the check names ci.yml makes
# differ, so renaming, adding or removing a job means updating the list too.
#
# A job's check name is its `name:` (its id when it has none), with each
# `${{ matrix.<key> }}` expanded over the key's inline list, e.g.
# `test-${{ matrix.os }}` and `os: [ubuntu-latest, macos-latest]` make
# test-ubuntu-latest and test-macos-latest. A matrix job whose name has no
# matrix expression gets GitHub's suffix: each combination's values in key
# order, in parentheses, e.g. `name: test` with `os: [a, b]` and
# `node: [22]` makes `test (a, 22)` and `test (b, 22)`. GitHub's docs give
# that key order, and a real run shows it: actions/setup-node's versions.yml
# job `allow-alpha` (keys `os`, then `node-version`) runs as
# `allow-alpha (ubuntu-latest, 27)`. A matrix this cannot expand
# (include, exclude, a list that is not inline, a nested or empty value, a
# matrix job with no name, a `strategy:` not written as a block) is an
# error, never a guess. So is an unquoted value that GitHub reads as a
# boolean (`true`, `False`), null (`null`, `~`) or a number other than a
# plain integer of up to 15 digits (`3.10` is the number 3.1; `022`, `-1`,
# `1.`, `1e3`, `0x1F`, `0o17`, `.inf`), or one that starts with a YAML
# indicator (`*a`, `&a x`, `!!str x`): quote it, and the name has the text
# as written. GitHub reads plain scalars by the YAML 1.2 core schema:
# actions/runner (b5b7986) src/Sdk/WorkflowParser/Conversion/
# YamlObjectReader.cs, MatchNull, MatchBoolean, MatchInteger and
# MatchFloat; that is also why a workflow's `on:` key is text. So the
# YAML 1.1-only forms (`yes`, `No`, `off`, `y`, `1_000`, `1:20`, `0b1`,
# `-0x1F`) are text and pass, as are near-misses such as `0X1F` and `0o8`.
#
# AOS_CI_CHECKS_DEFAULT is split on spaces (here and in the pr-skills
# scripts), so a required check name with a space (`test (a, 22)`) cannot be
# listed: it fails as missing, with a note to rename the job.
#
# The jobs block must be in the shape this reads, or it is an error: each job
# id on a line of its own, `  <id>:` (two spaces, only a ` # comment` after
# it), its keys four spaces in, and a one-line `name:` value (plain, or quoted
# with no escapes). Any other line less than four spaces in under `jobs:`
# (`  extra: {runs-on: x}`, `  extra: &a`, `  extra :`, `  "extra":`), a tab
# in its first four columns, or a `name:` that is empty, starts with a YAML
# indicator or runs onto the next line fails, so no spelling hides a job.
# A CRLF line end reads as LF (one trailing carriage return per line is
# dropped, as YAML does); a carriage return anywhere else is an error. A
# column-0 line inside the jobs block must be a top-level `<key>:` (which
# ends the block), and `jobs:` may appear once.
#
#   usage: scripts/check-ci-checks.sh [<workflow> [<env-file>]]
#
# Exit 0 when the names match; 1 when they differ; 2 when a file cannot be
# read or parsed: no jobs, no AOS_CI_CHECKS_DEFAULT line, a matrix this cannot
# expand, a name with an unclosed quote, or a jobs-block line in a shape this
# does not read (above).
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
  BEGIN {
    id = "[A-Za-z_][A-Za-z0-9_-]*"
    topkey = "^(\"" id "\"|" q id q "|" id "):([ \t]|$)"
  }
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
    if (s == "" || s ~ /^#/) fail("job `" job "`: its `name:` has no value on its line")
    if (s ~ /^([&*!|>{%@`[]|[-?:]([ \t]|$))/) fail("job `" job "`: its name `" s "` starts with a YAML indicator: write it plain or quoted")
    if (c == "\"" || c == q) {
      rest = substr(s, 2)
      if (c == "\"" && index(rest, "\\")) fail("job `" job "`: escapes in a quoted name are not supported: `" s "`")
      if (c == q && index(rest, q q)) fail("job `" job "`: escapes in a quoted name are not supported: `" s "`")
      if (!index(rest, c)) fail("unclosed quote in `" s "`")
      s = substr(rest, 1, index(rest, c) - 1)
      rest = trim(substr(rest, index(rest, c) + 1))
      if (rest != "" && rest !~ /^#/) fail("text after the quoted value `" s "`")
      if (s == "") fail("job `" job "`: its `name:` is empty")
      return s
    }
    sub(/[ \t]+#.*$/, "", s)
    return trim(s)
  }
  # 1 when GitHub reads the unquoted value v as a number (other than a
  # plain integer, printed as written), a boolean or null, not as text:
  # the YAML 1.2 core schema, as the header says.
  function nonstring(v) {
    if (v ~ /^(0|[1-9][0-9]*)$/) return length(v) > 15
    if (v ~ /^0x[0-9A-Fa-f]+$/ || v ~ /^0o[0-7]+$/) return 1
    # A float, which also covers every other integer (`022`, `-1`, `+1`).
    if (v ~ /^[-+]?(\.[0-9]+|[0-9]+(\.[0-9]*)?)([eE][-+]?[0-9]+)?$/) return 1
    if (v ~ /^([-+]?\.(inf|Inf|INF)|\.(nan|NaN|NAN))$/) return 1
    return v ~ /^(~|null|Null|NULL|true|True|TRUE|false|False|FALSE)$/
  }
  function fail(msg) { print "error: " FILENAME ":" FNR ": " msg > "/dev/stderr"; bad = 1; exit 2 }
  function flush(   n, names, count, i, j, k, key, ref, vals, nv, done, out, outc, suffix, sc) {
    if (job == "") return
    n = (name != "") ? name : job
    if (name == "" && has_matrix) fail("matrix job `" job "` has no name: give it one")
    if (has_matrix && nkeys == 0) fail("job `" job "`: its matrix has no inline lists")
    count = 1; names[1] = n
    # A name with no matrix expression: GitHub appends each combination of
    # the values, in key order, as ` (v1, v2)`. A name with any (even one this
    # cannot expand) gets no suffix; the loop below expands or rejects it.
    if (has_matrix && n !~ /\$\{\{[^}]*matrix/) {
      sc = 1; suffix[1] = ""
      for (k = 1; k <= nkeys; k++) {
        nv = split(matrix[mkeys[k]], vals, ",")
        outc = 0
        for (i = 1; i <= sc; i++)
          for (j = 1; j <= nv; j++) { outc++; out[outc] = suffix[i] (k > 1 ? ", " : "") unquote(vals[j]) }
        sc = outc
        for (i = 1; i <= sc; i++) suffix[i] = out[i]
      }
      count = sc
      for (i = 1; i <= sc; i++) names[i] = n " (" suffix[i] ")"
    }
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
  # A CRLF line end reads as LF; any other carriage return is an error.
  { sub(/\r$/, "") }
  /\r/ { fail("a carriage return inside a line") }
  # A key line may end in a ` # comment`; the comment is dropped.
  /^jobs:([ \t]+#.*)?[ \t]*$/ {
    if (jobs_seen) fail("a second `jobs:` key")
    flush(); jobs_seen = 1; in_jobs = 1; next
  }
  $0 ~ ("^([\"" q "]jobs[\"" q "]|jobs[ \t]+):") { fail("write the jobs key as `jobs:`") }
  !in_jobs { next }
  /^[ \t]*(#.*)?$/ { next }
  /^\t|^ \t|^  \t|^   \t/ { fail("a tab in the indentation at job depth") }
  # Column 0 ends the jobs block only at a top-level key; YAML allows
  # nothing else there.
  /^[^ ]/ {
    if ($0 !~ topkey) fail("a line at column 0 inside the jobs block: `" $0 "`")
    flush(); in_jobs = 0; next
  }
  /^  [A-Za-z0-9_-]+:([ \t]+#.*)?[ \t]*$/ {
    flush()
    job = $0; sub(/^  /, "", job); sub(/:.*$/, "", job)
    name = ""; has_matrix = 0; in_matrix = 0; split("", matrix); split("", mkeys); nkeys = 0
    first = 1; after_name = 0
    next
  }
  # Fail closed: a line at job depth that is not a job id line above could
  # be a job spelled another way (`  extra: {runs-on: x}`, `  extra :`).
  indent($0) < 4 { fail("unrecognised line at job depth: `" $0 "`: write a job id as `  <id>:`, alone on its line") }
  job == "" { fail("a line before the first job: `" $0 "`: indent job ids two spaces") }
  first { first = 0; if (indent($0) != 4) fail("job `" job "`: indent its keys four spaces") }
  after_name { after_name = 0; if (indent($0) > 4) fail("job `" job "`: its `name:` runs onto the next line") }
  $0 ~ ("^    ([\"" q "]name[\"" q "]|name[ \t]+):") { fail("job `" job "`: write its name key as `name:`") }
  $0 ~ ("^ +([\"" q "](strategy|matrix)[\"" q "]|(strategy|matrix)[ \t]+):") { fail("job `" job "`: write its strategy and matrix keys as `strategy:` and `matrix:`") }
  # A flow, anchored or aliased strategy hides its matrix from this reader.
  /^    strategy:[ \t]*[^ \t#]/ { fail("job `" job "`: write its strategy as a block, `strategy:` alone on its line") }
  /^    name:([ \t]|$)/ { name = $0; sub(/^    name:/, "", name); name = scalar(name); after_name = 1; next }
  in_matrix && indent($0) <= matrix_indent { in_matrix = 0 }
  in_matrix && indent($0) == matrix_indent + 2 {
    entry = trim($0)
    key = entry; sub(/:.*/, "", key)
    if (key == "include" || key == "exclude") fail("job `" job "`: matrix " key " is not supported")
    if (entry !~ /^[A-Za-z0-9_-]+:[ \t]*\[.*\][ \t]*(#.*)?$/) fail("job `" job "`: matrix." key " is not an inline list")
    if (key in matrix) fail("job `" job "`: matrix." key " is listed twice")
    vals = entry; sub(/^[^[]*\[/, "", vals); sub(/\][^]]*$/, "", vals)
    if (vals ~ /[][{}]/) fail("job `" job "`: matrix." key " has a nested value")
    nv = split(vals, parts, ",")
    if (nv == 0) fail("job `" job "`: matrix." key " is an empty list")
    for (j = 1; j <= nv; j++) {
      part = trim(parts[j]); c = substr(part, 1, 1)
      if ((c == "\"" || c == q) && (length(part) < 2 || substr(part, length(part), 1) != c)) fail("job `" job "`: matrix." key ": a comma inside a quoted value is not supported")
      if (unquote(part) == "") fail("job `" job "`: matrix." key " has an empty value")
      if (c != "\"" && c != q && part ~ /^([&*!|>%@`]|[-?:]([ \t]|$))/) fail("job `" job "`: matrix." key ": `" part "` starts with a YAML indicator (an alias, anchor or tag is not its text): quote it")
      if (c != "\"" && c != q && nonstring(part)) fail("job `" job "`: matrix." key ": GitHub (YAML 1.2) reads `" part "` as a number, boolean or null, not as written: quote it")
    }
    matrix[key] = vals; nkeys++; mkeys[nkeys] = key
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
  case $name in
    *[[:space:]]*) note="; it has a space and the list splits on spaces, so rename the job (e.g. \`name: test-\${{ matrix.os }}\`)" ;;
    *) note="" ;;
  esac
  echo "error: \`$name\` is a check in $workflow but not in AOS_CI_CHECKS_DEFAULT ($env_file)$note" >&2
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
