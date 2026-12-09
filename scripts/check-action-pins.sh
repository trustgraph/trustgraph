#!/usr/bin/env bash
# Every `uses:` in the workflows must name a full commit SHA, so a moved tag
# cannot change what CI runs (docs/releasing.md, "Action pins"; #255). Local
# actions (`./...`) are exempt.
#
# It parses each file as YAML (scripts/check-action-pins.rb: Ruby's stdlib
# Psych, over libyaml; #325) and reads the value of every `uses` key in every
# mapping, wherever it sits: `jobs.<id>.steps[*].uses`, `jobs.<id>.uses` (a
# reusable workflow) and any other place, so no structure can hide one. A key
# counts however YAML spells it (quoted, escaped, an explicit `?` key, an
# alias); an alias value is read where its anchor points. Block-scalar text
# (`run: |`) is text.
#
# A value passes when it is `<owner>/<repo>[/<path>]@<40-hex sha>` or starts
# with `./`. Any other string fails: a tag, a branch, an expression, a
# `docker://` image (GitHub documents only `docker://<image>:<tag>`, which a
# push can move; a digest is not read either), and the `$/...` self-repository
# form, which this does not read yet. Any 40-hex ref passes: text alone cannot
# tell a SHA from a branch named with 40 hex digits.
#
# Fail closed (exit 2): a YAML syntax error, other than one document, a top
# level that is not a mapping, a key that is not a string (a mapping or
# sequence key, or a tag other than `!` or `!!str`), a `uses` value that is
# not a string (null, a bool, a number, a date, a mapping, a sequence, a tag
# other than `!` or `!!str`), an alias to no anchor before it, an anchor,
# alias or tag name libyaml ends where YAML 1.2 reads on (`&a?x`, `*a:x`, a
# tag holding `,` or `]`: this reads anchor and alias names of letters,
# digits, `_` and `-`, and `!`, `!!<name>` and `!<name>` tags), a NUL byte, a
# UTF-16 or UTF-32 byte-order mark, bytes that are not UTF-8, a UTF-8
# byte-order mark after the file's start, a CR (not in a CRLF), NEL, LS or PS
# anywhere (YAML parsers differ on whether those break a line), and
# collections nested too deep to walk.
#
#   usage: scripts/check-action-pins.sh [<workflow>...]
#   (default: .github/workflows/*.yml and *.yaml)
#
# Residual risk: this reads YAML as libyaml does, and GitHub's parser is
# another implementation. Known differences it does not guard: libyaml reads
# a quoted value whose later lines start at column 0 (YAML 1.2 wants them
# indented), and `{uses:a/b@v1}` is a syntax error to libyaml 0.2.1 (exit 2)
# and one plain key `uses:a/b@v1` to 0.2.5, as to YAML 1.2 (exit 0). A
# known false fail: libyaml ends a tag at `}` but then wants a blank, so
# `{k: !a}` is a syntax error (exit 2).
#
# Exit 0 when every `uses` value is pinned; 1 when one is not; 2 when a file
# cannot be read or parsed as above, there are no files, or Ruby or its Psych
# library is missing.
# Needs `ruby` (2.6 or newer) on PATH: GitHub's Ubuntu runners have it.
#
# Tests: scripts/test/test_check_action_pins.sh.
set -euo pipefail

command -v ruby > /dev/null || { echo "error: ruby not found on PATH (this reads YAML with Ruby's Psych)" >&2; exit 2; }
here=$(cd "$(dirname "$0")" && pwd)
if [ "$#" -eq 0 ]; then
  cd "$here/.."
  shopt -s nullglob
  set -- .github/workflows/*.yml .github/workflows/*.yaml
  shopt -u nullglob
  [ "$#" -gt 0 ] || { echo "error: no workflow files in .github/workflows" >&2; exit 2; }
fi
[ -r "$here/check-action-pins.rb" ] || { echo "error: cannot read $here/check-action-pins.rb" >&2; exit 2; }
exec ruby "$here/check-action-pins.rb" "$@"
