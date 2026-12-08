#!/usr/bin/env bash
# Every `uses:` in the workflows must name a full commit SHA, so a moved tag
# cannot change what CI runs (docs/releasing.md, "Action pins"; #255). Local
# actions (`./...`) are exempt.
#
# A `uses:` line must be in the shape this reads, or it is an error:
# `uses: <value>` or `- uses: <value>` at any indent (spaces only), the value
# plain or quoted ('...' or "..."), and only a ` # comment` after it. Any
# other line with a `uses` key (`- {uses: x}`, `"uses": x`, `uses :`, a value
# on the next line, a plain value that does not start with a letter, digit,
# `.` or `/`: an anchor, alias, block scalar or expression) fails. So does
# a key that could be `uses` without spelling it on its line (#261): an
# explicit key (`? uses`), an alias key (`*k : x`) or a double-quoted key with
# an escape (`"\x75ses": x`), also inside `{}` or `[]`, whatever the key
# says. So does a key split from its `:` across lines, as a flow mapping
# allows (`- {name: x, uses` then `  : actions/foo@v1}`): a line whose first
# character after the indent is `:`, or whose first `"` closes a quoted key
# opened on an earlier line (`"u\` then `ses": x`, an escaped line break;
# `"::` passes, for `echo "::error::x"`).
# Any 40-hex ref passes: text alone cannot tell a SHA from a branch
# named with 40 hex digits.
# Whole-line comments are skipped. A CRLF line end reads as LF.
#
#   usage: scripts/check-action-pins.sh [<workflow>...]
#   (default: .github/workflows/*.yml and *.yaml)
#
# Exit 0 when every `uses:` is pinned; 1 when one is not; 2 when a file
# cannot be read, there are no files, or a `uses` line is in a shape this
# does not read.
#
# Tests: scripts/test/test_check_action_pins.sh.
set -euo pipefail

if [ "$#" -eq 0 ]; then
  cd "$(dirname "$0")/.."
  shopt -s nullglob
  set -- .github/workflows/*.yml .github/workflows/*.yaml
  shopt -u nullglob
  [ "$#" -gt 0 ] || { echo "error: no workflow files in .github/workflows" >&2; exit 2; }
fi

# A line with a `uses` key, however spelled.
key_re="uses[\"']?[[:space:]]*:"
# A key that may be `uses` spelled another way (#261), at a key's place
# (line start after any `- `, or after `{`, `,` or `[`): explicit `?`, an
# alias, or double-quoted with an escape (after any anchor or tag).
at_key="(^[[:space:]]*(-[[:space:]]+)*|[{,[][[:space:]]*)"
hidden_re=("$at_key\\?([[:space:]]|$)"
  "$at_key\\*[^[:space:]]+[[:space:]]*:([[:space:]]|$)"
  "$at_key([&!][^[:space:]]*[[:space:]]+)*\"[^\"]*\\\\[^\"]*\"[[:space:]]*:")
# A key split from its `:` across lines (#266): a `:` first on its line, or a
# line whose first `"` ends a quoted key begun on an earlier line (a `::`
# there is a workflow command's text, `echo "::error::x"`, and passes).
split_re=('^[[:space:]]*:' '^[^"]*"[[:space:]]*:([^:]|$)')
# The one shape read: indent, optional `- `, `uses:`, a value, a comment.
line_re="^ *(- +)?uses: +([A-Za-z0-9./][^[:space:]\"'#]*|\"[^\"]*\"|'[^']*')( +#.*)?$"
pinned_re='^[A-Za-z0-9_.-]+/[A-Za-z0-9_./-]+@[0-9a-f]{40}$'

unpinned=0 unparsed=0 count=0
for f in "$@"; do
  if [ ! -r "$f" ] || [ -d "$f" ]; then
    echo "error: cannot read $f" >&2
    unparsed=1
    continue
  fi
  n=0
  while IFS= read -r line || [ -n "$line" ]; do
    n=$((n + 1))
    line=${line%$'\r'}
    [[ $line =~ ^[[:space:]]*# ]] && continue
    for re in "${hidden_re[@]}"; do
      if [[ $line =~ $re ]]; then
        echo "error: $f:$n: a key that may be \`uses\` spelled another way (an explicit \`?\` key, an alias key or an escaped quoted key; write the key plainly): $line" >&2
        unparsed=1
        continue 2
      fi
    done
    for re in "${split_re[@]}"; do
      if [[ $line =~ $re ]]; then
        echo "error: $f:$n: a key whose \`:\` is on another line (a \`:\` first on its line, or a quoted key begun on an earlier line; write the key and its \`:\` on one line): $line" >&2
        unparsed=1
        continue 2
      fi
    done
    [[ $line =~ $key_re ]] || continue
    if ! [[ $line =~ $line_re ]]; then
      echo "error: $f:$n: a \`uses\` line in a shape this does not read (write \`uses: <action>@<sha> # <tag>\`): $line" >&2
      unparsed=1
      continue
    fi
    count=$((count + 1))
    value=${BASH_REMATCH[2]}
    case $value in \"*\" | \'*\') value=${value:1:${#value}-2} ;; esac
    case $value in ./*) continue ;; esac
    if ! [[ $value =~ $pinned_re ]]; then
      echo "error: $f:$n: \`$value\` is not pinned to a full commit SHA (write \`<action>@<40-hex sha> # <tag>\`)" >&2
      unpinned=1
    fi
  done < "$f"
done

[ "$unparsed" = 0 ] || exit 2
[ "$unpinned" = 0 ] || exit 1
echo "all $count uses: lines in $# workflow files are pinned to a commit SHA"
