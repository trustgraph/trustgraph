#!/usr/bin/env bash
# Fixture tests for scripts/check-ci-checks.sh: each case writes a small
# workflow and env file, runs the script on them, and checks its exit code
# (0 match, 1 differ, 2 unreadable or unparsable) and one line of its output.
#
#   usage: scripts/test/test_check_ci_checks.sh
set -euo pipefail
cd "$(dirname "$0")/../.."

work=$(mktemp -d "${TMPDIR:-/tmp}/test-check-ci-checks.XXXXXX")
trap 'chmod -R u+r "$work"; rm -rf "$work"' EXIT
pass=0 fail=0
ok()  { echo "ok   - $1"; pass=$((pass + 1)); }
bad() { echo "FAIL - $1"; fail=$((fail + 1)); }

S=scripts/check-ci-checks.sh
WF=$work/ci.yml
ENV=$work/env

# set_env <names>: an env file listing <names> as AOS_CI_CHECKS_DEFAULT.
set_env() { printf 'AOS_REPO=x/y\nAOS_CI_CHECKS_DEFAULT="%s"\n' "$1" > "$ENV"; }

# run <what> <code> [<text>]: run the script on $WF and $ENV; expect exit
# <code> and, when given, <text> somewhere in its stdout or stderr.
run() {
  local what=$1 want=$2 text=${3:-} got=0 out
  out=$("$S" "$WF" "$ENV" 2>&1) || got=$?
  if [ "$got" != "$want" ]; then
    bad "$what: expected exit $want, got $got: $out"
  elif [ -n "$text" ] && ! printf '%s\n' "$out" | grep -qF -- "$text"; then
    bad "$what: output lacks \`$text\`: $out"
  else
    ok "$what"
  fi
}

# The repo's own files match.
got=0; out=$("$S" 2>&1) || got=$?
if [ "$got" = 0 ]; then ok "repo ci.yml matches .aos-pr-skills.env"; else bad "repo files: exit $got: $out"; fi

cat > "$WF" <<'YAML'
name: CI
on: [push]
jobs:
  lint:
    name: lint
    runs-on: ubuntu-latest
  test:
    name: test-${{ matrix.os }}
    strategy:
      matrix:
        os: [ubuntu-latest, "macos-latest"]
  deny:
    runs-on: ubuntu-latest
  coverage:
    name: coverage
YAML
set_env "lint test-ubuntu-latest test-macos-latest deny"
run "matching names" 0 "matches the 4 required checks"

set_env "lint test-ubuntu-latest deny"
run "a matrix name missing from the list" 1 "\`test-macos-latest\` is a check"

set_env "lint test-ubuntu-latest test-macos-latest deny coverage"
run "informational check in the list" 1 "\`coverage\` is informational"

set_env "lint lint test-ubuntu-latest test-macos-latest deny"
run "a name listed twice" 1 "names a check more than once: lint"

# A renamed job: the old name is listed, the new one is not.
sed 's/^  deny:$/  licenses:/' "$WF" > "$work/renamed.yml" && mv "$work/renamed.yml" "$WF"
set_env "lint test-ubuntu-latest test-macos-latest deny"
run "renamed job, new name" 1 "\`licenses\` is a check in $WF but not in AOS_CI_CHECKS_DEFAULT"
run "renamed job, old name" 1 "\`deny\` is in AOS_CI_CHECKS_DEFAULT ($ENV) but no job"

# Trailing YAML comments on the jobs, job-id, name and matrix lines.
cat > "$WF" <<'YAML'
jobs:   # the checks
  lint:  # the linters
    name: lint # same as the id
  test:
    name: "test-${{ matrix.os }}"  # one per os
    strategy:
      matrix:  # inline lists only
        os: [ubuntu-latest] # more later
  hash:
    name: 'a#b' # a quoted # is not a comment
  coverage:
    name: coverage
YAML
set_env "lint test-ubuntu-latest a#b"
run "trailing comments parse" 0 "matches the 3 required checks"

# A new nameless job whose id line has a comment must be seen (#236: it was
# skipped, so the check passed).
cat > "$WF" <<'YAML'
jobs:
  lint:
    name: lint
  coverage:
    name: coverage
  extra:  # x
    runs-on: ubuntu-latest
YAML
set_env "lint"
run "commented job id is a job" 1 "\`extra\` is a check in $WF but not in AOS_CI_CHECKS_DEFAULT"

# A name with a space is reported whole, not word by word.
cat > "$WF" <<'YAML'
jobs:
  native:
    name: Native macOS
  coverage:
    name: coverage
YAML
set_env "lint"
run "a name with a space is one name" 1 "\`Native macOS\` is a check"

# Matrices the script cannot expand are errors (exit 2), never guesses.
cat > "$WF" <<'YAML'
jobs:
  test:
    name: test-${{ matrix.os }}
    strategy:
      matrix:
        include:
          - os: ubuntu-latest
  coverage:
    name: coverage
YAML
set_env "test-ubuntu-latest"
run "matrix include" 2 "matrix include is not supported"

cat > "$WF" <<'YAML'
jobs:
  test:
    strategy:
      matrix:
        os: [ubuntu-latest]
  coverage:
    name: coverage
YAML
run "nameless matrix job" 2 "has no name"

cat > "$WF" <<'YAML'
jobs:
  test:
    name: test-${{ matrix.os }}
  coverage:
    name: coverage
YAML
run "matrix key with no list" 2 "matrix.os has no inline list"

cat > "$WF" <<'YAML'
jobs:
  lint:
    name: "lint # unclosed
  coverage:
    name: coverage
YAML
run "unclosed quote in a name" 2 "unclosed quote"

printf 'on: [push]\n' > "$WF"
run "no jobs block" 2 "no jobs found"

# Unreadable or missing files exit 2.
printf 'jobs:\n  lint:\n    name: lint\n  coverage:\n    name: coverage\n' > "$WF"
set_env "lint"
run "fixture sanity" 0
printf 'AOS_REPO=x/y\n' > "$ENV"
run "no AOS_CI_CHECKS_DEFAULT line" 2 "no AOS_CI_CHECKS_DEFAULT"
set_env "lint"
rm "$WF"
run "missing workflow" 2 "cannot read $WF"
printf 'jobs:\n  lint:\n    name: lint\n  coverage:\n    name: coverage\n' > "$WF"
if [ "$(id -u)" != 0 ]; then
  chmod 000 "$ENV"
  run "unreadable env file" 2 "cannot read $ENV"
  chmod 644 "$ENV"
fi

# A parse error (exit 2) must stop the script at the parse: its one output
# line is the parser's error. Each case below puts the bad job LAST, after
# good jobs `lint` and `coverage` with only `lint` listed, so the names
# already read match: a parser error that exits 0, or an exit 2 the script
# ignores, ends at exit 0 ("matches") and fails the case, instead of exiting
# 2 through "no jobs found" as a bad first job would.
GOOD='jobs:
  lint:
    name: lint
  coverage:
    name: coverage
'
# parse_error <what> <text>: like run with exit 2, and the output must be
# exactly one line.
parse_error() {
  local what=$1 text=$2 got=0 out
  out=$("$S" "$WF" "$ENV" 2>&1) || got=$?
  if [ "$got" != 2 ]; then
    bad "$what: expected exit 2, got $got: $out"
  elif ! printf '%s\n' "$out" | grep -qF -- "$text"; then
    bad "$what: output lacks \`$text\`: $out"
  elif [ "$(printf '%s\n' "$out" | wc -l | tr -d ' ')" != 1 ]; then
    bad "$what: expected one error line: $out"
  else
    ok "$what"
  fi
}
# bad_last <what> <text> <tail>: $GOOD then <tail> (printf format, so \r
# and \t work), with only `lint` listed; expect a parse error with <text>.
bad_last() {
  # shellcheck disable=SC2059 # the tail is a printf format on purpose
  { printf '%s' "$GOOD"; printf "$3"; } > "$WF"
  set_env "lint"
  parse_error "$1 (bad job last)" "$2"
}

printf '%s' "$GOOD" > "$WF"; set_env "lint"
run "good jobs alone match" 0 "matches the 1 required checks"

# #236 review, finding 2: the bad job after good ones.
bad_last "unclosed quote" "unclosed quote" '  bad:\n    name: "unclosed\n'
bad_last "text after a quoted name" "text after the quoted value" '  bad:\n    name: "lint"x\n'
# shellcheck disable=SC2016 # ${{ }} is workflow text, not shell
bad_last "matrix include" "matrix include is not supported" \
  '  bad:\n    name: t-${{ matrix.os }}\n    strategy:\n      matrix:\n        include:\n          - os: u\n'
# shellcheck disable=SC2016 # ${{ }} is workflow text, not shell
bad_last "matrix exclude" "matrix exclude is not supported" \
  '  bad:\n    name: t-${{ matrix.os }}\n    strategy:\n      matrix:\n        os: [u]\n        exclude:\n          - os: u\n'
# shellcheck disable=SC2016 # ${{ }} is workflow text, not shell
bad_last "matrix list not inline" "matrix.os is not an inline list" \
  '  bad:\n    name: t-${{ matrix.os }}\n    strategy:\n      matrix:\n        os:\n          - u\n'
# shellcheck disable=SC2016 # ${{ }} is workflow text, not shell
bad_last "matrix not a block" "the matrix is not a block" \
  '  bad:\n    name: t-${{ matrix.os }}\n    strategy:\n      matrix: ${{ fromJSON(x) }}\n'
bad_last "nameless matrix job" "has no name" \
  '  bad:\n    strategy:\n      matrix:\n        os: [u]\n'
# shellcheck disable=SC2016 # ${{ }} is workflow text, not shell
bad_last "matrix key with no list" "matrix.os has no inline list" '  bad:\n    name: t-${{ matrix.os }}\n'
# shellcheck disable=SC2016 # ${{ }} is workflow text, not shell
bad_last "name it cannot expand" "cannot expand its name" '  bad:\n    name: t-${{ github.ref }}\n'

# #236 review, finding 1: every other spelling of a job id at job depth is an
# error, never skipped.
bad_last "flow-mapping job" "unrecognised line at job depth" '  extra: {runs-on: u}\n'
bad_last "anchored job" "unrecognised line at job depth" '  extra: &x\n    runs-on: u\n'
bad_last "tagged job" "unrecognised line at job depth" '  extra: !!map\n    runs-on: u\n'
bad_last "space before the colon" "unrecognised line at job depth" '  extra :\n    runs-on: u\n'
bad_last "quoted job id" "unrecognised line at job depth" '  "extra":\n    runs-on: u\n'
bad_last "job id with a dot" "unrecognised line at job depth" '  ex.tra:\n    runs-on: u\n'
bad_last "job id one space in" "unrecognised line at job depth" ' extra:\n    runs-on: u\n'
bad_last "job id three spaces in" "unrecognised line at job depth" '   extra:\n    runs-on: u\n'
bad_last "job keys three spaces in" "unrecognised line at job depth" '  bad:\n   name: bad\n'
bad_last "tab before a job id" "a tab in the indentation" '\textra:\n    runs-on: u\n'
bad_last "job keys six spaces in" "indent its keys four spaces" '  bad:\n      name: bad\n'
bad_last "carriage return inside a line" "a carriage return inside a line" '  lint2:\r  extra:\n    runs-on: u\n'
bad_last "empty name" "has no value on its line" '  bad:\n    name:\n      bad\n'
bad_last "comment-only name" "has no value on its line" '  bad:\n    name: # later\n'
bad_last "anchored name" "starts with a YAML indicator" '  bad:\n    name: &n bad\n'
bad_last "aliased name" "starts with a YAML indicator" '  bad:\n    name: *n\n'
bad_last "block-scalar name" "starts with a YAML indicator" '  bad:\n    name: |\n      bad\n'
bad_last "escaped quoted name" "escapes in a quoted name" '  bad:\n    name: "b\\x61d"\n'
bad_last "quoted name key" "write its name key as \`name:\`" '  bad:\n    "name": bad\n'
bad_last "space before the name colon" "write its name key as \`name:\`" '  bad:\n    name : bad\n'
bad_last "name runs onto the next line" "runs onto the next line" '  bad:\n    name: bad\n      more\n'

# The jobs block indented four spaces: the first line is not a job id.
printf 'jobs:\n    lint:\n        name: lint\n' > "$WF"; set_env "lint"
parse_error "jobs indented four spaces" "a line before the first job"
# The bad-first fixtures above, held to one error line too.
printf 'jobs:\n  lint:\n    name: "lint # unclosed\n  coverage:\n    name: coverage\n' > "$WF"
parse_error "unclosed quote, bad job first" "unclosed quote"

# CRLF line ends read as LF: a CRLF file parses, and a job id line with a
# CRLF end in an LF file is a job, not a skipped line.
printf 'jobs:\r\n  lint:\r\n    name: lint\r\n  coverage:\r\n    name: coverage\r\n' > "$WF"; set_env "lint"
run "CRLF line ends" 0 "matches the 1 required checks"
printf '%s  extra:\r\n    runs-on: u\n' "$GOOD" > "$WF"; set_env "lint"
run "CRLF job id line in an LF file" 1 "\`extra\` is a check in $WF but not in AOS_CI_CHECKS_DEFAULT"

# A plain name keeps a `#` with no space before it; a quoted one rejects text
# after its closing quote.
printf 'jobs:\n  lint:\n    name: lint#x\n  coverage:\n    name: coverage\n' > "$WF"
set_env "lint#x"
run "unquoted name keeps lint#x" 0 "matches the 1 required checks"
set_env "lint"
run "unquoted lint#x is not lint" 1 "\`lint#x\` is a check"
printf 'jobs:\n  lint:\n    name: "lint"x\n  coverage:\n    name: coverage\n' > "$WF"
parse_error "text after a quoted name, bad job first" "text after the quoted value"

echo "$pass passed, $fail failed"
[ "$fail" -eq 0 ]
