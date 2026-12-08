#!/usr/bin/env bash
# Fixture tests for scripts/check-action-pins.sh: each case writes a small
# workflow, runs the script on it, and checks its exit code (0 pinned,
# 1 unpinned, 2 unreadable or unparsable) and one line of its output.
#
#   usage: scripts/test/test_check_action_pins.sh
set -euo pipefail
cd "$(dirname "$0")/../.."

work=$(mktemp -d "${TMPDIR:-/tmp}/test-check-action-pins.XXXXXX")
trap 'chmod -R u+r "$work"; rm -rf "$work"' EXIT
pass=0 fail=0
ok()  { echo "ok   - $1"; pass=$((pass + 1)); }
bad() { echo "FAIL - $1"; fail=$((fail + 1)); }

S=scripts/check-action-pins.sh
WF=$work/ci.yml
SHA=8fccf151e3ba8038c300f83b40c8fd1e94f9c5ce

# run <what> <code> [<text>]: run the script on $WF; expect exit <code> and,
# when given, <text> somewhere in its stdout or stderr.
run() {
  local what=$1 want=$2 text=${3:-} got=0 out
  out=$("$S" "$WF" 2>&1) || got=$?
  if [ "$got" != "$want" ]; then
    bad "$what: expected exit $want, got $got: $out"
  elif [ -n "$text" ] && ! printf '%s\n' "$out" | grep -qF -- "$text"; then
    bad "$what: output lacks \`$text\`: $out"
  else
    ok "$what"
  fi
}
# line <what> <code> <text> <line>: a one-step workflow whose last line is
# <line> (printf format, so \t and \r work), after a pinned step.
line() {
  # shellcheck disable=SC2059 # the line is a printf format on purpose
  { printf 'jobs:\n  a:\n    steps:\n      - uses: actions/checkout@%s # v7\n' "$SHA"
    printf -- "$4"; printf '\n'; } > "$WF"
  run "$1" "$2" "$3"
}

# The repo's own workflows are pinned.
got=0; out=$("$S" 2>&1) || got=$?
if [ "$got" = 0 ]; then ok "repo workflows are pinned"; else bad "repo workflows: exit $got: $out"; fi

# Pinned spellings pass.
line "dash form" 0 "all 2 uses: lines" "      - uses: actions/setup-node@$SHA # v7"
line "key form under a step" 0 "all 2 uses: lines" "      - name: x\n        uses: actions/setup-node@$SHA"
line "double-quoted" 0 "all 2 uses: lines" "      - uses: \"actions/setup-node@$SHA\" # v7"
line "single-quoted" 0 "all 2 uses: lines" "        uses: 'actions/setup-node@$SHA'"
line "reusable workflow" 0 "all 2 uses: lines" "    uses: o/r/.github/workflows/w.yml@$SHA"
line "local action" 0 "all 2 uses: lines" "      - uses: ./.github/actions/setup"
line "quoted local action" 0 "all 2 uses: lines" "      - uses: \"./.github/actions/setup\""
line "CRLF line end" 0 "all 2 uses: lines" "      - uses: actions/setup-node@$SHA # v7\r"
line "whole-line comment" 0 "all 1 uses: lines" "      # - uses: actions/setup-node@v7"
line "prose without a key" 0 "all 1 uses: lines" "      - run: echo this step uses no action"

# Unpinned values fail (#255: two tags slipped past review).
line "a tag" 1 "\`actions/setup-node@v7\` is not pinned" "      - uses: actions/setup-node@v7"
line "a tag, key form" 1 "\`actions/setup-node@v7\` is not pinned" "        uses: actions/setup-node@v7 # $SHA"
line "a quoted tag" 1 "\`actions/setup-node@v7\` is not pinned" "      - uses: \"actions/setup-node@v7\""
line "a branch" 1 "\`actions/setup-node@main\` is not pinned" "      - uses: actions/setup-node@main"
line "a short sha" 1 "is not pinned" "      - uses: actions/setup-node@8fccf15"
line "an uppercase sha" 1 "is not pinned" "      - uses: actions/setup-node@8FCCF151E3BA8038C300F83B40C8FD1E94F9C5CE"
line "a 41-hex ref" 1 "is not pinned" "      - uses: actions/setup-node@${SHA}0"
line "no ref" 1 "\`actions/setup-node\` is not pinned" "      - uses: actions/setup-node"
line "a docker image" 1 "is not pinned" "      - uses: docker://alpine:3"

# Every unpinned line is reported, not just the first.
printf 'jobs:\n  a:\n    steps:\n      - uses: a/b@v1\n      - uses: c/d@v2\n' > "$WF"
got=0; out=$("$S" "$WF" 2>&1) || got=$?
if [ "$got" = 1 ] && printf '%s\n' "$out" | grep -qF 'a/b@v1' && printf '%s\n' "$out" | grep -qF 'c/d@v2'; then
  ok "reports each unpinned line"
else
  bad "reports each unpinned line: exit $got: $out"
fi

# Other spellings are read as YAML reads them (#325): an unpinned value
# fails (exit 1; the line reader failed these closed, exit 2), and text that
# is not YAML fails closed (exit 2).
Y="a YAML syntax error"
P="an anchor, alias or tag in a shape"
N="an alias to no anchor before it"
line "flow mapping" 1 "\`actions/setup-node@v7\` is not pinned" "      - {uses: actions/setup-node@v7}"
line "quoted key" 1 "\`actions/setup-node@v7\` is not pinned" "      - \"uses\": actions/setup-node@v7"
line "space before the colon" 1 "\`actions/setup-node@v7\` is not pinned" "      - uses : actions/setup-node@v7"
line "value on the next line" 1 "\`actions/setup-node@v7\` is not pinned" "      - uses:\n          actions/setup-node@v7"
line "anchor" 1 "\`actions/setup-node@v7\` is not pinned" "      - uses: &a actions/setup-node@v7"
line "alias" 2 "a shape this does not read" "      - uses: *a"
line "an expression" 1 "is not pinned" "      - uses: \${{ matrix.action }}"
line "block scalar" 1 "\`actions/setup-node@v7\` is not pinned" "      - uses: >-\n          actions/setup-node@v7"
line "tab indent" 2 "a shape this does not read" "\t- uses: actions/setup-node@$SHA"
line "text after the value" 1 "is not pinned" "      - uses: actions/setup-node@$SHA v7"
line "unclosed quote" 2 "a shape this does not read" "      - uses: \"actions/setup-node@$SHA"
line "text after the quote" 2 "a shape this does not read" "      - uses: \"actions/setup-node@$SHA\"x"
line "comment with no space" 1 "is not pinned" "      - uses: actions/setup-node@$SHA#v7"
line "carriage return inside" 2 "a shape this does not read" "      - uses: actions/setup-node@$SHA\r # v7"
line "a key in a trailing comment" 0 "all 1 uses: lines" "      - run: echo # uses: x@v1"

# #261: a key that spells `uses` another way is read as `uses` (#325). An
# alias key to no anchor, or a name libyaml ends early, fails closed.
line "explicit key" 1 "\`actions/setup-node@v7\` is not pinned" "      - ? uses\n        : actions/setup-node@v7"
line "explicit key in a flow mapping" 1 "\`actions/setup-node@v7\` is not pinned" "      - {? uses : actions/setup-node@v7}"
line "alias key" 2 "$N" "      - *k : actions/setup-node@v7"
line "alias key, no space" 2 "$P" "        *k: actions/setup-node@v7"
line "alias key in a flow mapping" 2 "$N" "      - {name: x, *k : actions/setup-node@v7}"
line "alias key in a flow sequence" 2 "$N" "      - [*k : actions/setup-node@v7]"
line "escaped key" 1 "\`actions/setup-node@v7\` is not pinned" "        \"\\\\x75ses\": actions/setup-node@v7"
line "escaped key in a flow mapping" 1 "\`actions/setup-node@v7\` is not pinned" "      - {\"u\\\\u0073es\": actions/setup-node@v7}"
line "anchored escaped key" 1 "\`actions/setup-node@v7\` is not pinned" "      - &a \"\\\\x75ses\": actions/setup-node@v7"
line "tagged escaped key" 1 "\`actions/setup-node@v7\` is not pinned" "      - !!str \"\\\\x75ses\": actions/setup-node@v7"
# Shell and YAML lines with a quoted or line-leading `:` pass (a key split
# from its `:` across lines is a syntax error to libyaml-family parsers,
# GitHub's among them, so it is not read; #266).
line "workflow command in a run line" 0 "all 1 uses: lines" "      - run: echo \"::error::bad tag\""
RUN="      - run: |\n          "
line "cut with a quoted colon" 0 "all 1 uses: lines" "$RUN"'cut -d":" -f1 f'
line "IFS of a quoted colon" 0 "all 1 uses: lines" "$RUN"'IFS=":" read -r a b'
line "awk with a quoted colon" 0 "all 1 uses: lines" "$RUN"'awk -F":" NF f'
line "emoji shortcode" 0 "all 1 uses: lines" "$RUN"'echo ":rocket: done"'
# shellcheck disable=SC2016 # the `$` is the fixture's text, not ours
{ line "colon builtin with a default" 0 "all 1 uses: lines" "$RUN"': "${VAR:?unset}"'
  line "colon builtin truncating a file" 0 "all 1 uses: lines" "$RUN"': > "$GITHUB_STEP_SUMMARY"'; }
line "env value of a quoted colon" 0 "all 1 uses: lines" "      - env:\n          SEP: \":\"\n        run: echo"
# A glob and a quoted escape that is not a key still read. An alias to no
# anchor before it is a YAML error: it fails closed (#325).
line "alias step" 2 "$N" "      - *step"
line "glob in a run line" 0 "all 1 uses: lines" "      - run: ls *.txt"
line "escape in a quoted value" 0 "all 1 uses: lines" "      - run: \"echo a\\\\tb: c\""

# #294: block-scalar text is text, so text in these shapes passes.
line "Markdown bold label in a body" 0 "all 1 uses: lines" "      - with:\n          body: |\n            - **Breaking**: x"
line "uses line in a run block" 0 "all 1 uses: lines" "${RUN}uses: actions/setup-node@v7"
line "ternary in a script block" 0 "all 1 uses: lines" "      - with:\n          script: |\n            const x = a\n              ? b\n              : c"
line "folded, chomped" 0 "all 1 uses: lines" "      - run: >-\n          uses: a/b@v1"
line "keep, indent indicator" 0 "all 1 uses: lines" "      - run: |+2\n          uses: a/b@v1"
line "indent then chomp indicator" 0 "all 1 uses: lines" "      - run: |2-\n          uses: a/b@v1"
line "header with a comment" 0 "all 1 uses: lines" "      - run: | # x\n          uses: a/b@v1"
# Spaces or tabs after a header (YAML allows them; hand-edited files have
# them) still open the block, on every header form and with a CRLF line end.
line "space after |" 0 "all 1 uses: lines" "      - run: | \n          uses: a/b@v1"
line "spaces after >" 0 "all 1 uses: lines" "      - run: >  \n          uses: a/b@v1"
line "space after |-" 0 "all 1 uses: lines" "      - run: |- \n          uses: a/b@v1"
line "space after >+" 0 "all 1 uses: lines" "      - run: >+ \n          uses: a/b@v1"
line "space after |2" 0 "all 1 uses: lines" "      - run: |2 \n          uses: a/b@v1"
line "space after >2-" 0 "all 1 uses: lines" "      - run: >2- \n          uses: a/b@v1"
line "tab after |" 0 "all 1 uses: lines" "      - run: |\t\n          uses: a/b@v1"
line "space and tab after |" 0 "all 1 uses: lines" "      - run: | \t\n          uses: a/b@v1"
line "tab before a header comment" 0 "all 1 uses: lines" "      - run: |\t# x\n          uses: a/b@v1"
line "space after a header comment" 0 "all 1 uses: lines" "      - run: | # x \n          uses: a/b@v1"
line "space after |, CRLF" 0 "all 1 uses: lines" "      - run: | \r\n          uses: a/b@v1\r"
# The block such a header opens still ends at its key's column.
line "next step after a header with a space" 1 "\`a/b@v1\` is not pinned" "      - run: | \n          echo\n      - uses: a/b@v1"
line "key at the column of a header with a tab" 1 "\`a/b@v1\` is not pinned" "      - run: >-\t\n          x\n        uses: a/b@v1"
line "blank lines inside a block" 0 "all 1 uses: lines" "$RUN"'echo\n\n  \n          uses: a/b@v1'
# The block ends at the first line at or left of its key's column, and that
# line and the ones after it are read.
line "key at the block's key column" 1 "\`a/b@v1\` is not pinned" "      - name: >\n          x\n        uses: a/b@v1"
line "next step after a block" 1 "\`a/b@v1\` is not pinned" "$RUN"'echo\n      - uses: a/b@v1'
line "nested key after a block ends" 1 "\`a/b@v1\` is not pinned" "$RUN"'echo\n      - with:\n          uses: a/b@v1'
line "comment line ends a block" 1 "\`a/b@v1\` is not pinned" "$RUN"'echo\n      # c\n        uses: a/b@v1'
# Headers the line reader did not read are YAML and pass (#325); text after
# a header is a syntax error.
line "header with no key" 0 "all 1 uses: lines" "      - with:\n          args:\n            - |\n              uses: a/b@v1"
line "anchor before the header" 0 "all 1 uses: lines" "        run: &a |\n          uses: a/b@v1"
line "tag before the header" 0 "all 1 uses: lines" "        run: !!str |\n          uses: a/b@v1"
line "quoted key before the header" 0 "all 1 uses: lines" "        \"run\": |\n          uses: a/b@v1"
line "tab before the header" 0 "all 1 uses: lines" "        run:\t|\n          uses: a/b@v1"
line "text after the header" 2 "$Y" "        run: | x\n          uses: a/b@v1"
# A quoted value over lines is read as YAML reads it (#325): a `key: |`
# line in it is text, and the steps after it are read. One still open at the
# end of the file is a syntax error.
line "header inside a double-quoted value" 1 "\`actions/setup-node@v7\` is not pinned" '      - run: "echo\nx: |\n  done"\n      - uses: actions/setup-node@v7'
line "header inside a single-quoted value" 1 "\`actions/setup-node@v7\` is not pinned" "      - run: 'echo\nx: |\n  done'\n      - uses: actions/setup-node@v7"
line "open quote in a flow mapping" 2 "$Y" '      - with: {a: b, c: "x'
line "open quote after a colon" 2 "$Y" '      - with: {"a":"x'
line "open quote in a flow sequence" 2 "$Y" "      - with: ['x"
line "open quote after a comma" 2 "$Y" '      - with: [a,"x'
line "open quote after a brace" 2 "$Y" "      - with: {'x"
line "escaped quote does not end it" 2 "$Y" '      - name: "a\\" b'
line "doubled single quote does not end it" 2 "$Y" "      - name: 'a ''x"
# Closed quotes, quotes inside a word and quotes in a comment pass.
line "apostrophe in a word" 0 "all 1 uses: lines" "      - name: it's done"
line "doubled single quote" 0 "all 1 uses: lines" "      - name: 'it''s'"
line "escaped backslash ends it" 0 "all 1 uses: lines" '      - name: "a\\\\"'
line "quote in a comment" 0 "all 1 uses: lines" '      - name: x # "y'
# A backslash in a `uses` value is read as YAML reads it (#325): an escaped
# quote does not end the value, and the steps after it are read.
line "escaped quote in a uses value" 1 "\`actions/setup-node@v7\` is not pinned" '      - if: false\n        uses: "./x\\"\nx: |\n  "\n      - uses: actions/setup-node@v7'
line "backslash in a double-quoted uses value" 0 "all 2 uses: lines" '      - uses: "./x\\\\y"'
line "backslash in a single-quoted uses value" 0 "all 2 uses: lines" "      - uses: './x\\y'"
line "backslash in a plain uses value" 0 "all 2 uses: lines" '      - uses: ./x\\y'
# A CR (not in a CRLF), NEL, LS or PS fails closed anywhere: YAML parsers
# differ on whether one starts a line, so a block-scalar line could hide a
# step.
L="a line break inside a line"
line "CR inside a run block" 2 "$L" "$RUN"'echo hi\r      - uses: actions/setup-node@v7'
line "NEL inside a run block" 2 "$L" "$RUN"'echo hi\302\205      - uses: actions/setup-node@v7'
line "LS inside a run block" 2 "$L" "$RUN"'echo hi\342\200\250      - uses: actions/setup-node@v7'
line "PS inside a run block" 2 "$L" "$RUN"'echo hi\342\200\251      - uses: actions/setup-node@v7'
line "CR inside a whole-line comment" 2 "$L" '      # c\r      - uses: actions/setup-node@v7'
line "NEL inside a trailing comment" 2 "$L" '      - name: x # c\302\205      - uses: actions/setup-node@v7'
line "CR before a CRLF line end" 2 "$L" '      - name: x\r\r'
# CRLF line ends still read as LF, in a block too, and other characters
# that share a byte with NEL, LS or PS pass.
line "CRLF lines in a run block" 0 "all 1 uses: lines" '      - run: |\r\n          echo hi\r\n      - name: x\r'
line "A with a ring (C3 85)" 0 "all 1 uses: lines" '      - name: \303\205ngstr\303\266m'
line "ellipsis (E2 80 A6)" 0 "all 1 uses: lines" '      - name: wait\342\200\246'
# A UTF-8 space (U+3000) after a `:` is no blank, so no header, in any
# locale. It needs a UTF-8 locale to test that (#303).
if locale -a 2>/dev/null | grep -ixE 'c\.utf-?8' >/dev/null; then
  LC_ALL=C.UTF-8 line "ideographic space after a colon" 0 "all 1 uses: lines" '      - name: a:\343\200\200| b'
else
  echo "skip - ideographic space after a colon: no C.UTF-8 locale"
fi
# A `: |` or `: >` inside a closed quoted value or a trailing comment is no
# header; a header with a quote in its comment still is.
line "pipe after a colon in a quoted value" 0 "all 1 uses: lines" '      - run: "grep -c x: | wc -l"'
line "pipe after a colon in a single-quoted value" 0 "all 1 uses: lines" "      - run: 'a: | b'"
line "folded header shape in a trailing comment" 0 "all 1 uses: lines" '      - run: echo # note: > here'
line "header with a quote in its comment" 0 "all 1 uses: lines" '      - run: | # "x\n          uses: a/b@v1'
line "anchor before a header with a quote in its comment" 0 "all 1 uses: lines" '        run: &a | # "x"\n          uses: a/b@v1'

# A step written as a flow mapping is read too (#325).
printf 'jobs:\n  a:\n    steps:\n      - uses: a/b@v1\n      - {uses: c/d@v2}\n' > "$WF"
run "parse error and unpinned line" 1 "\`a/b@v1\` is not pinned"

# A last line with no newline is still read.
printf 'jobs:\n  a:\n    steps:\n      - uses: a/b@v1' > "$WF"
run "no newline at the end" 1 "\`a/b@v1\` is not pinned"

# Missing or unreadable files exit 2.
rm -f "$WF"
run "missing workflow" 2 "cannot read $WF"
printf 'jobs: {}\n' > "$WF"
if [ "$(id -u)" != 0 ]; then
  chmod 000 "$WF"
  run "unreadable workflow" 2 "cannot read $WF"
  chmod 644 "$WF"
fi
mkdir "$work/dir.yml"
WF=$work/dir.yml run "a directory" 2 "cannot read $work/dir.yml"

# A CRLF line end with no comment after the value still reads as pinned.
line "CRLF line end, no comment" 0 "all 2 uses: lines" "      - uses: actions/setup-node@$SHA\r"
# Only `./` is local: another leading `.` is checked.
line "a dot that is not ./" 1 "\`.github/actions/x@v1\` is not pinned" "      - uses: .github/actions/x@v1"

# With no arguments: .yaml files are read too, and no workflow files exit 2.
repo=$work/repo
mkdir -p "$repo/scripts" "$repo/.github/workflows"
cp "$S" scripts/check-action-pins.rb "$repo/scripts/"
got=0; out=$("$repo/$S" 2>&1) || got=$?
if [ "$got" = 2 ] && printf '%s\n' "$out" | grep -qF 'no workflow files'; then ok "no workflow files"; else bad "no workflow files: exit $got: $out"; fi
printf 'jobs:\n  a:\n    steps:\n      - uses: a/b@v1\n' > "$repo/.github/workflows/w.yaml"
got=0; out=$("$repo/$S" 2>&1) || got=$?
if [ "$got" = 1 ] && printf '%s\n' "$out" | grep -qF 'a/b@v1'; then ok ".yaml workflow"; else bad ".yaml workflow: exit $got: $out"; fi

# #303: a quote inside a plain key is text, so the key's value can open a
# quote. YAML reads what that quote holds, and the steps after it (#325).
WF=$work/ci.yml
HID='\nx: |\n  "\n        uses: actions/setup-node@v7'
line "quote after a blank in a plain key" 1 "\`actions/setup-node@v7\` is not pinned" "      - a 'b: \"c'$HID"
line "quote after a colon in a plain key" 1 "\`actions/setup-node@v7\` is not pinned" "      - a:'b: \"c'$HID"
line "quote after a comma in a plain key" 1 "\`actions/setup-node@v7\` is not pinned" "      - a, 'b: \"c'$HID"
line "quote after a tab in a plain key" 1 "\`actions/setup-node@v7\` is not pinned" "      - a\t'b: \"c'$HID"
line "quote after a comma in a flow value" 2 "$Y" "      - with: {a: foo 'x, \"y'}$HID"
line "quote after a document marker" 2 "$Y" "--- \"a$HID"
line "quote after a sequence entry" 1 "\`actions/setup-node@v7\` is not pinned" '      - "c\n  k: |\n        "\n      - uses: actions/setup-node@v7'
line "open quote after a tag" 2 "$Y" '      - name: !!str "x'
# A quote inside an anchor, alias or tag fails closed; a flow collection
# over lines is YAML (#325).
line "quote in a tag" 2 "$P" "      - !a:'x b: \"c'$HID"
line "quote in a tag in a flow sequence" 2 "a shape this does not read" "      - with: [!a,'x \"y']$HID"
line "quote in an anchor" 2 "$Y" "      - name: &a'x \"y'$HID"
# An anchor or alias name with a `?` or `:` in it fails closed: libyaml
# ends the name there, where YAML 1.2 reads on, so the two would read the
# quote after the blank differently. A tag with one is a libyaml syntax
# error.
AQ='\n  k: |\n        "\n      - uses: actions/setup-node@v7'
line "anchor holding ? then a quote" 2 "$P" "      - name: x\n        with:\n          &a?x 'y: \"z'$AQ"
line "anchor holding : then a quote" 2 "$P" "      - name: x\n        with:\n          &a:x 'y: \"z'$AQ"
line "tag holding ? then a quote" 2 "$Y" "      - name: x\n        with:\n          !a?x 'y: \"z'$AQ"
line "tag holding : then a quote" 2 "$Y" "      - name: x\n        with:\n          !a:x 'y: \"z'$AQ"
line "anchor ending in : before a quote" 2 "$P" "      - name: x\n        with:\n          &a: 'y'"
line "anchor before a plain value" 0 "all 1 uses: lines" "      - name: &a x 'y"
# An alias the same: libyaml ends its name at a `?` or `:`.
line "alias holding ? then a quote" 2 "$Y" "      - name: &a x\n        with:\n          *a?x 'y: \"z'$AQ"
line "alias holding : then a quote" 2 "$Y" "      - name: &a x\n        with:\n          *a:x 'y: \"z'$AQ"
line "quote in an alias" 2 "$Y" "      - name: &a x\n        with:\n          *a'x \"y'$AQ"
line "alias value then a comment holding a quote" 0 "all 1 uses: lines" "      - name: &a x\n        with: *a # it's"
# After an alias and a blank, a quote opens a scalar, as after an anchor.
line "quote after an alias and a blank" 2 "$Y" "      - name: &a x\n        with: *a \"y$AQ"
line "quote after an alias in a sequence entry" 2 "$Y" "      - name: &a x\n      - *a \"y$AQ"
# A `?` key in a flow collection is read as YAML reads it (#325). A tag
# there fails closed: libyaml (0.2.1, and 0.2.5 for a verbatim `!<...>` tag)
# keeps `,`, `[`, `]`, `{` and `}` in a tag where other parsers end it, so
# this reads only `!`, `!!<name>` and `!<name>` tags followed by a blank.
line "explicit key then a quote in a flow mapping" 1 "\`actions/setup-node@v7\` is not pinned" "      - name: x\n        with: {?'y}\n  k: |\n        '}\n      - uses: actions/setup-node@v7"
line "explicit key then a quote in a flow sequence" 1 "\`actions/setup-node@v7\` is not pinned" "      - name: x\n        with: [?'y]\n  k: |\n        ']\n      - uses: actions/setup-node@v7"
line "explicit key after a comma in a flow mapping" 1 "\`actions/setup-node@v7\` is not pinned" "      - name: x\n        with: {a: x,?'y}\n  k: |\n        '}\n      - uses: actions/setup-node@v7"
line "explicit escaped key with no blank" 1 "\`actions/setup-node@v7\` is not pinned" '      - {?"\\x75ses": actions/setup-node@v7}'
# libyaml before 0.2.5 rejects a `?` inside a plain scalar in a flow
# collection (0.2.1 is macOS's /usr/bin/ruby); 0.2.5 (GitHub's Ubuntu
# runners) reads it: libyaml 0.2.5's Changes, PR #105, commit 1008696.
libyaml=$(ruby -rpsych -e 'print Psych::LIBYAML_VERSION')
want=0
case $libyaml in 0.1.* | 0.2.[0-4]) want=2 ;; esac
line "? inside a plain scalar in a flow sequence" "$want" "" "      - with: [a?b]"
# The same split for a `:` with no blank inside a flow mapping, one release
# earlier: 0.2.2 and later read one plain key `uses:a/b@v1`, as YAML 1.2
# does (#348): libyaml 0.2.2's Changes, PR #104, commit 20496ee.
want=0
case $libyaml in 0.1.* | 0.2.[01]) want=2 ;; esac
line "uses:value with no blank in a flow mapping" "$want" "" "      - {uses:a/b@v1}"
# An alias in a flow collection is YAML (#325). One with a `:` right after
# it fails closed: libyaml ends the name there, YAML 1.2 reads the `:` as
# part of it.
FA='      - name: &a x\n        with: '
line "alias then : then a quote in a flow sequence" 2 "$P" "${FA}[*a:'y]\n  k: |\n        ']\n      - uses: actions/setup-node@v7"
line "alias then : then a quote in a flow mapping" 2 "$P" "${FA}{*a:'y}\n  k: |\n        '}\n      - uses: actions/setup-node@v7"
line "alias, blank, : then a quote in a flow sequence" 1 "\`actions/setup-node@v7\` is not pinned" "${FA}[*a :'y]\n  k: |\n        ']\n      - uses: actions/setup-node@v7"
line "alias key with no blank in a flow mapping" 2 "$P" "      - name: &k uses\n      - {*k:actions/setup-node@v7}"
line "alias after a comma in a flow sequence" 1 "\`actions/setup-node@v7\` is not pinned" "${FA}[x,*a :'y]\n  k: |\n        ']\n      - uses: actions/setup-node@v7"
line "alias value in a flow mapping" 0 "all 1 uses: lines" "${FA}{k: *a}"
line "* inside plain scalars in a flow sequence" 0 "all 1 uses: lines" "      - with: [release/*, a*b]"
line "quoted * in a flow sequence" 0 "all 1 uses: lines" "      - with:\n          branches: ['*']"
line "quoted glob in a flow sequence" 0 "all 1 uses: lines" "      - with:\n          paths: [\"**/*.md\"]"
line "quoted a*b" 0 "all 1 uses: lines" "      - name: \"a*b\"\n        with: {k: \"a*b\"}"
HS='\nx: |\n  "]\n      - uses: actions/setup-node@v7'
HM='\nx: |\n  "}\n      - uses: actions/setup-node@v7'
line "tag holding ] in a flow sequence" 2 "a shape this does not read" "      - with: [x, !!str] \"y$HS"
line "tag holding , in a flow sequence" 2 "a shape this does not read" "      - with: [!a,b] \"x$HS"
line "verbatim tag holding , and ]" 2 "$P" "      - with: [!<a,]> \"x$HS"
line "verbatim tag in a flow mapping" 2 "$P" "      - with: {a: b, k: !<a,]> \"x,$HM"
line "tag holding ] then text" 2 "a shape this does not read" "      - with: [!a]b \"x$HS"
line "tag holding ] before a single quote" 2 "a shape this does not read" "      - with: [!a] 'x\nx: |\n  ']\n      - uses: actions/setup-node@v7"
line "tag holding { in a flow mapping" 2 "$Y" "      - with: {k: !a{b c}"
line "tag holding } in a flow mapping" 2 "$Y" "      - with: {k: !a}"
line "tag holding only , in a flow mapping" 2 "a shape this does not read" "      - with: {k: !a,b \"x$HM"
line "tag holding only [ in a flow mapping" 2 "a shape this does not read" "      - with: {k: !a[b \"x$HM"
line "tag before a flow collection" 0 "all 1 uses: lines" "      - with: !t [a, b]"
line "verbatim tag holding , and ] outside a flow collection" 2 "$P" '      - name: !<a,]> "x"'
line "flow mapping over two lines" 0 "all 1 uses: lines" "      - with: {a: foo,\n          'x, \"y'}$HID"
line "flow sequence over two lines" 0 "all 1 uses: lines" "      - with: [a,\n          b]"
# Quotes inside plain values, after a tag, and closed flow collections pass.
line "quote after a blank in a plain value" 0 "all 1 uses: lines" "      - name: it 'quoted"
line "quote after a tab in a plain value" 0 "all 1 uses: lines" '      - name: a\t"b'
line "quoted value after a tag" 0 "all 1 uses: lines" "      - name: !!str 'x'"
line "closed flow collections" 0 "all 1 uses: lines" "      - with: {a: \"b\", c: [d, 'e'], f: {}}"
line "anchor at a flow sequence's end" 0 "all 1 uses: lines" '      - with: [x, &a]'
line "anchor at a flow mapping's end" 0 "all 1 uses: lines" '      - with: {a: &x}'
line "closed flow sequence" 0 "all 1 uses: lines" '      - with: [a, b]'
line "closed flow mapping" 0 "all 1 uses: lines" '      - with: {key: value}'
line "quoted ? and & in flow collections" 0 "all 1 uses: lines" "      - with: {a: \"a?b\", c: ['&x', \"!y\"]}"
# shellcheck disable=SC2016 # the `$` is the fixture's text, not ours
line "expression in a plain value" 0 "all 1 uses: lines" '      - if: ${{ a }}'
# A header comment needs no blank before its `#` (Ruby Psych reads it).
line "comment right after |" 0 "all 1 uses: lines" "      - run: |# x\n          uses: a/b@v1"
line "comment right after >2-" 0 "all 1 uses: lines" "      - run: >2-#x\n            uses: a/b@v1"
# A NUL byte or a UTF-16 or UTF-32 byte-order mark fails the file: a
# workflow is read as UTF-8.
E="an encoding this does not read"
U16="jobs:\n  a:\n    steps:\n      - run: |\n          x\342\200\250      - uses: a/b@v1\n"
# shellcheck disable=SC2059 # the text is a printf format on purpose
{ printf "$U16" | iconv -f UTF-8 -t UTF-16 > "$WF"
  run "UTF-16 with a byte-order mark" 2 "$E"
  printf "$U16" | iconv -f UTF-8 -t UTF-16LE > "$WF"
  run "UTF-16LE, no byte-order mark" 2 "$E"
  printf "$U16" | iconv -f UTF-8 -t UTF-32BE > "$WF"
  run "UTF-32BE, no byte-order mark" 2 "$E"; }
line "a NUL in a UTF-8 line" 2 "$E" '      - name: a\000b'
printf '\377\376jobs: {}\n' > "$WF"
run "UTF-16LE byte-order mark, no NUL" 2 "$E"
printf '\376\377jobs: {}\n' > "$WF"
run "UTF-16BE byte-order mark, no NUL" 2 "$E"
# A UTF-8 byte-order mark is read at the file's start and fails elsewhere
# (a top-level sequence is no workflow: exit 2, #325).
printf '\357\273\277- uses: a/b@v1\n' > "$WF"
run "UTF-8 byte-order mark at the start" 2 "the top level is not a mapping"
printf '\357\273\277? uses\n: a/b@v1\n' > "$WF"
run "explicit key after a UTF-8 byte-order mark" 1 "\`a/b@v1\` is not pinned"
line "UTF-8 byte-order mark after the start" 2 "a byte-order mark (U+FEFF)" '---\n\357\273\277? uses\n: a/b@v1'

# #325: the held cases of #304, read as YAML.
line "more-indented line after a pinned value" 1 "\`actions/setup-node@$SHA }*a\` is not pinned" "      - uses: actions/setup-node@$SHA\n          }*a"
line "aliases in a flow sequence" 0 "all 1 uses: lines" "      - name: &a x\n        with: [*a, *a]"
line "merge key in a flow mapping" 0 "all 1 uses: lines" "      - env: &e {A: b}\n      - env: {<<: *e}"
line "alias then text after a flow mapping" 2 "$Y" "      - with: {k: \"v\"} *a 'y"
line "tag at a flow sequence's end" 2 "a shape this does not read" "      - with: [a, !!str]"
# A `uses` value through an alias is read where its anchor points; a step
# reused by an alias is read where it is written.
line "alias to an unpinned value" 1 "\`a/b@v1\` is not pinned" "      - name: &u a/b@v1\n        uses: *u"
line "alias to a pinned value" 0 "all 2 uses: lines" "      - name: &u actions/setup-node@$SHA\n        uses: *u"
line "step reused by an alias" 1 "\`a/b@v1\` is not pinned" "      - &s\n        uses: a/b@v1\n      - *s"
# An alias names the latest anchor of its name before it (#348).
line "alias to a re-defined anchor" 1 "\`a/b@v1\` is not pinned" "      - name: &u actions/setup-node@$SHA\n      - name: &u a/b@v1\n        uses: *u"
# A `uses` value that is not a string, and a key that is not one, fail
# closed.
V="a \`uses\` value that is not a string"
line "empty uses value" 2 "$V" "      - uses:"
line "number as a uses value" 2 "$V" "      - uses: 1.0"
line "date as a uses value" 2 "$V" "      - uses: 2024-01-01"
line "sequence as a uses value" 2 "$V" "      - uses: [actions/setup-node@$SHA]"
line "binary tag on a uses value" 2 "$V" "      - uses: !!binary YQ=="
line "non-specific tag on a uses value" 1 "\`a/b@v1\` is not pinned" "      - uses: ! a/b@v1"
line "sequence as a key" 2 "a key that is not a string" "      - ? [uses]\n        : a/b@v1"
line "binary tag on a key" 2 "a key that is not a string" "      - !!binary dXNlcw==: a/b@v1"
# Forms GitHub documents that this does not pass: a docker image (even by
# digest) and the self-repository `$/` form.
line "docker image by digest" 1 "is not pinned" "      - uses: docker://alpine@sha256:$SHA${SHA:0:24}"
# shellcheck disable=SC2016 # the `$` is the fixture's text, not ours
line "self-repository reference" 1 "is not pinned" '      - uses: $/.github/actions/x'
# A workflow is one UTF-8 document.
printf 'jobs: {}\n---\njobs: {}\n' > "$WF"
run "two documents" 2 "2 YAML documents"
printf 'jobs:\n  a:\n    steps:\n      - name: \377\n' > "$WF"
run "bytes that are not UTF-8" 2 "not UTF-8"
printf '\357\273\277jobs:\n  a:\n    steps:\n      - uses: a/b@v1\n' > "$WF"
run "UTF-8 byte-order mark before a mapping" 1 "\`a/b@v1\` is not pinned"
# A parse error in one file wins over an unpinned value in another: exit 2.
printf 'jobs:\n  a:\n    steps:\n      - uses: a/b@v1\n' > "$work/a.yml"
printf 'jobs:\n\t- x\n' > "$WF"
got=0; out=$("$S" "$work/a.yml" "$WF" 2>&1) || got=$?
if [ "$got" = 2 ] && printf '%s\n' "$out" | grep -qF 'a/b@v1' && printf '%s\n' "$out" | grep -qF "$Y"; then
  ok "parse error in one file, unpinned value in another"
else
  bad "parse error in one file, unpinned value in another: exit $got: $out"
fi
# Nesting too deep to walk fails closed (#348).
ruby -e 'n = 20_000; print "jobs:", "\n [" * n, "\n ]" * n, "\n"' > "$WF"
run "nested too deep" 2 "nested too deep"
# No Psych: exit 2, not Ruby's 1 for an uncaught error (#348). RUBYLIB,
# not RUBYOPT's -I, carries the path: RUBYOPT splits on blanks, so a
# $TMPDIR with a space in it would break the -I.
mkdir "$work/nopsych"
echo "raise LoadError, 'cannot load such file -- psych'" > "$work/nopsych/psych.rb"
printf 'jobs: {}\n' > "$WF"
RUBYLIB="$work/nopsych" run "no Psych" 2 "cannot load Ruby's Psych"
# No ruby on PATH: exit 2.
got=0; out=$(PATH=/nonexistent /bin/bash "$S" "$WF" 2>&1) || got=$?
if [ "$got" = 2 ] && printf '%s\n' "$out" | grep -qF 'ruby not found'; then ok "no ruby"; else bad "no ruby: exit $got: $out"; fi

echo "$pass passed, $fail failed"
[ "$fail" -eq 0 ]
