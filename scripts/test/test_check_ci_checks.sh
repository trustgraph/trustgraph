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

echo "$pass passed, $fail failed"
[ "$fail" -eq 0 ]
