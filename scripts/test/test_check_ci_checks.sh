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
  { printf '%s' "$GOOD"; printf -- "$3"; } > "$WF"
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

# #251 item 1: a flow, anchored or aliased strategy hides its matrix, so it
# is an error, never the bare job id.
bad_last "nameless flow-style matrix job" "write its strategy as a block" \
  '  bad:\n    strategy: {matrix: {os: [a, b]}}\n'
bad_last "named flow-style matrix job" "write its strategy as a block" \
  '  bad:\n    name: bad\n    strategy: {matrix: {os: [a, b]}}\n'
bad_last "aliased strategy" "write its strategy as a block" '  bad:\n    name: bad\n    strategy: *s\n'
bad_last "quoted strategy key" "write its strategy and matrix keys" \
  '  bad:\n    name: bad\n    "strategy":\n      matrix:\n        os: [a]\n'
bad_last "quoted matrix key" "write its strategy and matrix keys" \
  '  bad:\n    name: bad\n    strategy:\n      "matrix":\n        os: [a]\n'
bad_last "matrix with no lists" "its matrix has no inline lists" \
  '  bad:\n    name: bad\n    strategy:\n      matrix:\n      fail-fast: false\n'
bad_last "empty matrix list" "matrix.os is an empty list" \
  '  bad:\n    name: bad\n    strategy:\n      matrix:\n        os: []\n'
bad_last "empty matrix value" "matrix.os has an empty value" \
  '  bad:\n    name: bad\n    strategy:\n      matrix:\n        os: [a, ]\n'
bad_last "nested matrix value" "matrix.os has a nested value" \
  '  bad:\n    name: bad\n    strategy:\n      matrix:\n        os: [{a: 1}]\n'
bad_last "comma in a quoted matrix value" "a comma inside a quoted value" \
  '  bad:\n    name: bad\n    strategy:\n      matrix:\n        os: ["a, b"]\n'
bad_last "matrix key twice" "matrix.os is listed twice" \
  '  bad:\n    name: bad\n    strategy:\n      matrix:\n        os: [a]\n        os: [b]\n'

# #251 item 2: a named matrix job with no matrix expression in its name gets
# GitHub's suffix, the values in key order (actions/setup-python's
# `Test setup-python (macos-15-intel)`, actions/setup-node's
# `allow-alpha (macos-latest, 27)`).
cat > "$WF" <<'YAML'
jobs:
  test:
    name: test
    strategy:
      matrix:
        os: [ubuntu-latest, "macos-latest"]
        node: [22, '24']
  coverage:
    name: coverage
YAML
set_env "test (ubuntu-latest, 22) test (ubuntu-latest, 24) test (macos-latest, 22) test (macos-latest, 24)"
run "named matrix job without a matrix expression" 1 "\`test (ubuntu-latest, 22)\` is a check"
# The list splits on spaces, so the suffixed names cannot be listed; the
# bare name is not a check either.
set_env "test"
run "bare name of a suffixed matrix job" 1 "\`test\` is in AOS_CI_CHECKS_DEFAULT ($ENV) but no job"
printf 'jobs:\n  t:\n    name: t\n    strategy:\n      matrix:\n        os: [a]\n  coverage:\n    name: coverage\n' > "$WF"
set_env "t"
run "one-key suffix" 1 "\`t (a)\` is a check"
# A name with a matrix expression gets no suffix, even when it names only
# some keys (this repo's npm.yml `Native ${{ matrix.target }}`).
# shellcheck disable=SC2016 # ${{ }} is workflow text, not shell
printf 'jobs:\n  t:\n    name: t-${{ matrix.os }}\n    strategy:\n      matrix:\n        os: [a]\n        node: [22]\n  coverage:\n    name: coverage\n' > "$WF"
set_env "t-a"
run "partial matrix expression, no suffix" 0 "matches the 1 required checks"

# #251 item 3: column 0 inside the jobs block ends it only at a top-level key.
bad_last "column-0 non-key line" "a line at column 0 inside the jobs block" 'oops\n  extra:\n    runs-on: u\n'
bad_last "column-0 list item" "a line at column 0 inside the jobs block" '- oops\n'
bad_last "second jobs key" "a second \`jobs:\` key" 'env:\n  X: y\njobs:\n  extra:\n    runs-on: u\n'
bad_last "quoted second jobs key" "write the jobs key as \`jobs:\`" '"jobs":\n  extra:\n    runs-on: u\n'
printf '%senv:\n  X: y\n"on":\n  push:\n' "$GOOD" > "$WF"; set_env "lint"
run "top-level keys after the jobs block" 0 "matches the 1 required checks"

# #251 item 4: a single-quoted name with a doubled quote says so.
bad_last "doubled single quote in a name" "escapes in a quoted name are not supported" "  bad:\n    name: 'it''s'\n"
bad_last "empty quoted name" "its \`name:\` is empty" "  bad:\n    name: ''\n"

# #262 item 1: the list splits on spaces, so a required name with a space
# fails with a note to rename the job.
SP="it has a space and the list splits on spaces"
printf 'jobs:\n  t:\n    name: t\n    strategy:\n      matrix:\n        os: [a]\n        node: [22]\n  coverage:\n    name: coverage\n' > "$WF"
set_env "t"
run "suffixed matrix name has a space" 1 "\`t (a, 22)\` is a check in $WF but not in AOS_CI_CHECKS_DEFAULT ($ENV); $SP"
printf 'jobs:\n  lint:\n    name: Lint code\n  coverage:\n    name: coverage\n' > "$WF"
set_env "Lint code"
run "plain name with a space" 1 "\`Lint code\` is a check in $WF but not in AOS_CI_CHECKS_DEFAULT ($ENV); $SP"
printf '%s' "$GOOD" > "$WF"; set_env "lint"
out=$("$S" "$WF" "$ENV" 2>&1 || true)
if printf '%s\n' "$out" | grep -qF "$SP"; then bad "no space note on a match: $out"; else ok "no space note on a match"; fi

# #262 item 4: an unquoted matrix value GitHub's YAML 1.2 core schema reads
# as a number (other than a plain integer), a boolean or null fails; quoted,
# it is text as written.
NS="as a number, boolean or null, not as written: quote it"
for v in 3.10 022 1e3 2E-3 -1 +1 .5 1. 0x1F 0o17 .inf -.Inf .NaN true True FALSE '~' null NULL 1234567890123456; do
  bad_last "unquoted matrix value $v" "GitHub (YAML 1.2) reads \`$v\` $NS" "  bad:\n    name: bad\n    strategy:\n      matrix:\n        v: [$v]\n"
done
# An unquoted value that starts with a YAML indicator (alias, anchor, tag)
# is not its text either.
for v in '*a' '&a x' '!!str 3.10'; do
  bad_last "matrix value $v" "\`$v\` starts with a YAML indicator" "  bad:\n    name: bad\n    strategy:\n      matrix:\n        v: [$v]\n"
done
# shellcheck disable=SC2016 # ${{ }} is workflow text, not shell
printf 'jobs:\n  t:\n    name: t-${{ matrix.v }}\n    strategy:\n      matrix:\n        v: [22, "3.10", '"'"'true'"'"', 18.x, 1.2.3, v3.10]\n  coverage:\n    name: coverage\n' > "$WF"
set_env "t-22 t-3.10 t-true t-18.x t-1.2.3 t-v3.10"
run "quoted, integer and text matrix values" 0 "matches the 6 required checks"

# YAML 1.1-only forms (and `0X1F`, `0o8`, no form in either) are text under
# YAML 1.2, which GitHub follows: they pass, and the name has them as written.
# shellcheck disable=SC2016 # ${{ }} is workflow text, not shell
printf 'jobs:\n  t:\n    name: t-${{ matrix.v }}\n    strategy:\n      matrix:\n        v: [yes, No, on, OFF, y, N, 1_000, 1:20, 0b101, 0X1F, 0o8, -0x1F]\n  coverage:\n    name: coverage\n' > "$WF"
set_env "t-yes t-No t-on t-OFF t-y t-N t-1_000 t-1:20 t-0b101 t-0X1F t-0o8 t--0x1F"
run "YAML 1.1-only matrix values are text" 0 "matches the 12 required checks"

echo "$pass passed, $fail failed"
[ "$fail" -eq 0 ]
