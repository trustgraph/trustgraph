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

# Shapes it does not read fail closed (exit 2), never pass.
line "flow mapping" 2 "a shape this does not read" "      - {uses: actions/setup-node@v7}"
line "quoted key" 2 "a shape this does not read" "      - \"uses\": actions/setup-node@v7"
line "space before the colon" 2 "a shape this does not read" "      - uses : actions/setup-node@v7"
line "value on the next line" 2 "a shape this does not read" "      - uses:\n          actions/setup-node@v7"
line "anchor" 2 "a shape this does not read" "      - uses: &a actions/setup-node@v7"
line "alias" 2 "a shape this does not read" "      - uses: *a"
line "an expression" 2 "a shape this does not read" "      - uses: \${{ matrix.action }}"
line "block scalar" 2 "a shape this does not read" "      - uses: >-\n          actions/setup-node@v7"
line "tab indent" 2 "a shape this does not read" "\t- uses: actions/setup-node@$SHA"
line "text after the value" 2 "a shape this does not read" "      - uses: actions/setup-node@$SHA v7"
line "unclosed quote" 2 "a shape this does not read" "      - uses: \"actions/setup-node@$SHA"
line "text after the quote" 2 "a shape this does not read" "      - uses: \"actions/setup-node@$SHA\"x"
line "comment with no space" 2 "a shape this does not read" "      - uses: actions/setup-node@$SHA#v7"
line "carriage return inside" 2 "a shape this does not read" "      - uses: actions/setup-node@$SHA\r # v7"
line "a key in a trailing comment" 2 "a shape this does not read" "      - run: echo # uses: x@v1"

# #261: a key that may be `uses` without spelling it on its line fails closed.
H="spelled another way"
line "explicit key" 2 "$H" "      - ? uses\n        : actions/setup-node@v7"
line "explicit key in a flow mapping" 2 "$H" "      - {? uses : actions/setup-node@v7}"
line "alias key" 2 "$H" "      - *k : actions/setup-node@v7"
line "alias key, no space" 2 "$H" "        *k: actions/setup-node@v7"
line "alias key in a flow mapping" 2 "$H" "      - {name: x, *k : actions/setup-node@v7}"
line "alias key in a flow sequence" 2 "$H" "      - [*k : actions/setup-node@v7]"
line "escaped key" 2 "$H" "        \"\\\\x75ses\": actions/setup-node@v7"
line "escaped key in a flow mapping" 2 "$H" "      - {\"u\\\\u0073es\": actions/setup-node@v7}"
line "anchored escaped key" 2 "$H" "      - &a \"\\\\x75ses\": actions/setup-node@v7"
line "tagged escaped key" 2 "$H" "      - !!str \"\\\\x75ses\": actions/setup-node@v7"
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
# An alias as a whole value, a glob and a quoted escape that is not a key
# still read.
line "alias step" 0 "all 1 uses: lines" "      - *step"
line "glob in a run line" 0 "all 1 uses: lines" "      - run: ls *.txt"
line "escape in a quoted value" 0 "all 1 uses: lines" "      - run: \"echo a\\\\tb: c\""

# #294: block-scalar text is skipped, so text in these shapes passes.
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
# A block-scalar header in another shape fails closed (exit 2).
B="a block-scalar header in a shape"
line "header with no key" 2 "$B" "      - with:\n          args:\n            - |\n              uses: a/b@v1"
line "anchor before the header" 2 "$B" "        run: &a |\n          uses: a/b@v1"
line "tag before the header" 2 "$B" "        run: !!str |\n          uses: a/b@v1"
line "quoted key before the header" 2 "$B" "        \"run\": |\n          uses: a/b@v1"
line "tab before the header" 2 "$B" "        run:\t|\n          uses: a/b@v1"
line "text after the header" 2 "$B" "        run: | x\n          uses: a/b@v1"
# A quoted value left open at its line's end fails closed: libyaml-family
# parsers read its next lines at any indent, so a `key: |` line in it would
# hide the steps after it.
Q="a quoted value that does not end on its line"
line "header inside a double-quoted value" 2 "$Q" '      - run: "echo\nx: |\n  done"\n      - uses: actions/setup-node@v7'
line "header inside a single-quoted value" 2 "$Q" "      - run: 'echo\nx: |\n  done'\n      - uses: actions/setup-node@v7"
line "open quote in a flow mapping" 2 "$Q" '      - with: {a: b, c: "x'
line "open quote after a colon" 2 "$Q" '      - with: {"a":"x'
line "open quote in a flow sequence" 2 "$Q" "      - with: ['x"
line "open quote after a comma" 2 "$Q" '      - with: [a,"x'
line "open quote after a brace" 2 "$Q" "      - with: {'x"
line "escaped quote does not end it" 2 "$Q" '      - name: "a\\" b'
line "doubled single quote does not end it" 2 "$Q" "      - name: 'a ''x"
# Closed quotes, quotes inside a word and quotes in a comment pass.
line "apostrophe in a word" 0 "all 1 uses: lines" "      - name: it's done"
line "doubled single quote" 0 "all 1 uses: lines" "      - name: 'it''s'"
line "escaped backslash ends it" 0 "all 1 uses: lines" '      - name: "a\\\\"'
line "quote in a comment" 0 "all 1 uses: lines" '      - name: x # "y'
# A backslash in a `uses` value fails closed: in double quotes it can
# escape the closing quote, so the scalar stays open and a `key: |` line
# after it would hide the steps after that.
line "escaped quote in a uses value" 2 "a shape this does not read" '      - if: false\n        uses: "./x\\"\nx: |\n  "\n      - uses: actions/setup-node@v7'
line "backslash in a double-quoted uses value" 2 "a shape this does not read" '      - uses: "./x\\\\y"'
line "backslash in a single-quoted uses value" 2 "a shape this does not read" "      - uses: './x\\y'"
line "backslash in a plain uses value" 2 "a shape this does not read" '      - uses: ./x\\y'
# A line break bash `read` does not split on fails closed anywhere: a YAML
# parser may start a new line there, so a block-scalar line could hide a step.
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
# Bytes in any locale: a UTF-8 space (U+3000) after a `:` is no space, so
# no header. It needs a UTF-8 locale to test that (#303).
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
line "anchor before a header with a quote in its comment" 2 "$B" '        run: &a | # "x"\n          uses: a/b@v1'

# A parse error wins over an unpinned line elsewhere: exit 2.
printf 'jobs:\n  a:\n    steps:\n      - uses: a/b@v1\n      - {uses: c/d@v2}\n' > "$WF"
run "parse error and unpinned line" 2 "a shape this does not read"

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
cp "$S" "$repo/scripts/"
got=0; out=$("$repo/$S" 2>&1) || got=$?
if [ "$got" = 2 ] && printf '%s\n' "$out" | grep -qF 'no workflow files'; then ok "no workflow files"; else bad "no workflow files: exit $got: $out"; fi
printf 'jobs:\n  a:\n    steps:\n      - uses: a/b@v1\n' > "$repo/.github/workflows/w.yaml"
got=0; out=$("$repo/$S" 2>&1) || got=$?
if [ "$got" = 1 ] && printf '%s\n' "$out" | grep -qF 'a/b@v1'; then ok ".yaml workflow"; else bad ".yaml workflow: exit $got: $out"; fi

# #303: a quote opens a scalar only where a node starts. Inside a plain key
# it is text, so the key's value can open a quote that hides a header.
WF=$work/ci.yml
HID='\nx: |\n  "\n        uses: actions/setup-node@v7'
line "quote after a blank in a plain key" 2 "$Q" "      - a 'b: \"c'$HID"
line "quote after a colon in a plain key" 2 "$Q" "      - a:'b: \"c'$HID"
line "quote after a comma in a plain key" 2 "$Q" "      - a, 'b: \"c'$HID"
line "quote after a tab in a plain key" 2 "$Q" "      - a\t'b: \"c'$HID"
line "quote after a comma in a flow value" 2 "$Q" "      - with: {a: foo 'x, \"y'}$HID"
line "quote after a document marker" 2 "$Q" "--- \"a$HID"
line "quote after a sequence entry" 2 "$Q" '      - "c\n  k: |\n        "\n      - uses: actions/setup-node@v7'
line "open quote after a tag" 2 "$Q" '      - name: !!str "x'
# A quote inside an anchor or tag, and a flow collection over lines, fail.
T="an anchor or tag with a quote in it"
line "quote in a tag" 2 "$T" "      - !a:'x b: \"c'$HID"
line "quote in a tag in a flow sequence" 2 "$T" "      - with: [!a,'x \"y']$HID"
line "quote in an anchor" 2 "$T" "      - name: &a'x \"y'$HID"
# An anchor or tag with a `?` or `:` before its end fails: libyaml ends an
# anchor there and starts a plain scalar, so the quote after the blank is
# text and `"z'` opens a scalar that hides the steps after it.
AQ='\n  k: |\n        "\n      - uses: actions/setup-node@v7'
line "anchor holding ? then a quote" 2 "$T" "      - name: x\n        with:\n          &a?x 'y: \"z'$AQ"
line "anchor holding : then a quote" 2 "$T" "      - name: x\n        with:\n          &a:x 'y: \"z'$AQ"
line "tag holding ? then a quote" 2 "$T" "      - name: x\n        with:\n          !a?x 'y: \"z'$AQ"
line "tag holding : then a quote" 2 "$T" "      - name: x\n        with:\n          !a:x 'y: \"z'$AQ"
line "anchor ending in : before a quote" 0 "all 1 uses: lines" "      - name: x\n        with:\n          &a: 'y'"
line "anchor before a plain value" 0 "all 1 uses: lines" "      - name: &a x 'y"
# An alias the same: libyaml ends its name at a `?` or `:`.
line "alias holding ? then a quote" 2 "$T" "      - name: &a x\n        with:\n          *a?x 'y: \"z'$AQ"
line "alias holding : then a quote" 2 "$T" "      - name: &a x\n        with:\n          *a:x 'y: \"z'$AQ"
line "quote in an alias" 2 "$T" "      - name: &a x\n        with:\n          *a'x \"y'$AQ"
line "alias value then a comment holding a quote" 0 "all 1 uses: lines" "      - name: &a x\n        with: *a # it's"
# After an alias and a blank, a quote opens a scalar, as after an anchor.
line "quote after an alias and a blank" 2 "$Q" "      - name: &a x\n        with: *a \"y$AQ"
line "quote after an alias in a sequence entry" 2 "$Q" "      - name: &a x\n      - *a \"y$AQ"
# Anchors, tags and explicit keys are not read in a flow collection: any
# `&`, `!` or `?` outside quotes there fails. libyaml (0.2.1, and 0.2.5 for
# a verbatim `!<...>` tag) keeps `,`, `[`, `]`, `{` and `}` in a tag, and
# reads `?` there as a key whatever follows, so a quote after either opens
# a scalar that hides the steps after it.
TF="an anchor, tag or explicit key"
line "explicit key then a quote in a flow mapping" 2 "$TF" "      - name: x\n        with: {?'y}\n  k: |\n        '}\n      - uses: actions/setup-node@v7"
line "explicit key then a quote in a flow sequence" 2 "$TF" "      - name: x\n        with: [?'y]\n  k: |\n        ']\n      - uses: actions/setup-node@v7"
line "explicit key after a comma in a flow mapping" 2 "$TF" "      - name: x\n        with: {a: x,?'y}\n  k: |\n        '}\n      - uses: actions/setup-node@v7"
line "explicit escaped key with no blank" 2 "$TF" '      - {?"\\x75ses": actions/setup-node@v7}'
line "? inside a plain scalar in a flow sequence" 2 "$TF" "      - with: [a?b]"
# An alias at a node start in a flow collection fails too: libyaml reads
# the `:` after it as a value indicator, blank or not, so the quote after
# that opens a scalar that hides the steps after it.
TA="or an alias at a node's start"
FA='      - name: &a x\n        with: '
line "alias then : then a quote in a flow sequence" 2 "$TA" "${FA}[*a:'y]\n  k: |\n        ']\n      - uses: actions/setup-node@v7"
line "alias then : then a quote in a flow mapping" 2 "$TA" "${FA}{*a:'y}\n  k: |\n        '}\n      - uses: actions/setup-node@v7"
line "alias, blank, : then a quote in a flow sequence" 2 "$TA" "${FA}[*a :'y]\n  k: |\n        ']\n      - uses: actions/setup-node@v7"
line "alias key with no blank in a flow mapping" 2 "$TA" "      - name: &k uses\n      - {*k:actions/setup-node@v7}"
line "alias after a comma in a flow sequence" 2 "$TA" "${FA}[x,*a :'y]\n  k: |\n        ']\n      - uses: actions/setup-node@v7"
line "alias value in a flow mapping" 2 "$TA" "${FA}{k: *a}"
line "* inside plain scalars in a flow sequence" 0 "all 1 uses: lines" "      - with: [release/*, a*b]"
line "quoted * in a flow sequence" 0 "all 1 uses: lines" "      - with:\n          branches: ['*']"
line "quoted glob in a flow sequence" 0 "all 1 uses: lines" "      - with:\n          paths: [\"**/*.md\"]"
line "quoted a*b" 0 "all 1 uses: lines" "      - name: \"a*b\"\n        with: {k: \"a*b\"}"
HS='\nx: |\n  "]\n      - uses: actions/setup-node@v7'
HM='\nx: |\n  "}\n      - uses: actions/setup-node@v7'
line "tag holding ] in a flow sequence" 2 "$TF" "      - with: [x, !!str] \"y$HS"
line "tag holding , in a flow sequence" 2 "$TF" "      - with: [!a,b] \"x$HS"
line "verbatim tag holding , and ]" 2 "$TF" "      - with: [!<a,]> \"x$HS"
line "verbatim tag in a flow mapping" 2 "$TF" "      - with: {a: b, k: !<a,]> \"x,$HM"
line "tag holding ] then text" 2 "$TF" "      - with: [!a]b \"x$HS"
line "tag holding ] before a single quote" 2 "$TF" "      - with: [!a] 'x\nx: |\n  ']\n      - uses: actions/setup-node@v7"
line "tag holding { in a flow mapping" 2 "$TF" "      - with: {k: !a{b c}"
line "tag holding } in a flow mapping" 2 "$TF" "      - with: {k: !a}"
line "tag holding only , in a flow mapping" 2 "$TF" "      - with: {k: !a,b \"x$HM"
line "tag holding only [ in a flow mapping" 2 "$TF" "      - with: {k: !a[b \"x$HM"
line "tag before a flow collection" 0 "all 1 uses: lines" "      - with: !t [a, b]"
line "verbatim tag holding , and ] outside a flow collection" 0 "all 1 uses: lines" '      - name: !<a,]> "x"'
line "flow mapping over two lines" 2 "a flow collection" "      - with: {a: foo,\n          'x, \"y'}$HID"
line "flow sequence over two lines" 2 "a flow collection" "      - with: [a,\n          b]"
# Quotes inside plain values, after a tag, and closed flow collections pass.
line "quote after a blank in a plain value" 0 "all 1 uses: lines" "      - name: it 'quoted"
line "quote after a tab in a plain value" 0 "all 1 uses: lines" '      - name: a\t"b'
line "quoted value after a tag" 0 "all 1 uses: lines" "      - name: !!str 'x'"
line "closed flow collections" 0 "all 1 uses: lines" "      - with: {a: \"b\", c: [d, 'e'], f: {}}"
line "anchor at a flow sequence's end" 2 "$TF" '      - with: [x, &a]'
line "anchor at a flow mapping's end" 2 "$TF" '      - with: {a: &x}'
line "closed flow sequence" 0 "all 1 uses: lines" '      - with: [a, b]'
line "closed flow mapping" 0 "all 1 uses: lines" '      - with: {key: value}'
line "quoted ? and & in flow collections" 0 "all 1 uses: lines" "      - with: {a: \"a?b\", c: ['&x', \"!y\"]}"
# shellcheck disable=SC2016 # the `$` is the fixture's text, not ours
line "expression in a plain value" 0 "all 1 uses: lines" '      - if: ${{ a }}'
# A header comment needs no blank before its `#` (Ruby Psych reads it).
line "comment right after |" 0 "all 1 uses: lines" "      - run: |# x\n          uses: a/b@v1"
line "comment right after >2-" 0 "all 1 uses: lines" "      - run: >2-#x\n            uses: a/b@v1"
# A NUL byte or a UTF-16 or UTF-32 byte-order mark fails the file: bash
# `read` drops NULs, so the file would read as other text.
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
# A UTF-8 byte-order mark is read at the file's start and fails elsewhere.
printf '\357\273\277- uses: a/b@v1\n' > "$WF"
run "UTF-8 byte-order mark at the start" 1 "\`a/b@v1\` is not pinned"
printf '\357\273\277? uses\n: a/b@v1\n' > "$WF"
run "explicit key after a UTF-8 byte-order mark" 2 "$H"
line "UTF-8 byte-order mark after the start" 2 "a byte-order mark (U+FEFF)" '---\n\357\273\277? uses\n: a/b@v1'

echo "$pass passed, $fail failed"
[ "$fail" -eq 0 ]
