#!/usr/bin/env bash
# Every `uses:` in the workflows must name a full commit SHA, so a moved tag
# cannot change what CI runs (docs/releasing.md, "Action pins"; #255). Local
# actions (`./...`) are exempt.
#
# A `uses:` line must be in the shape this reads, or it is an error:
# `uses: <value>` or `- uses: <value>` at any indent (spaces only), the value
# plain or quoted ('...' or "..."), with no backslash, and only a
# ` # comment` after it. Any other line with a `uses` key (`- {uses: x}`,
# `"uses": x`, `uses :`, a value on the next line, a plain value that does
# not start with a letter, digit, `.` or `/`: an anchor, alias, block scalar
# or expression) fails. So does a key that could be `uses` without spelling
# it on its line (#261): an explicit key (`? uses`), an alias key (`*k : x`)
# or a double-quoted key with an escape (`"\x75ses": x`), also inside `{}` or
# `[]`, whatever the key says.
# The text of a block scalar (`run: |`, `script: >-`) is skipped (#294): every
# line after a `<key>: |` or `<key>: >` header (chomping and indentation
# indicators allowed, then only spaces or tabs and a `# comment` after at
# least one of them) that is blank or more indented than the key's own
# column. So a `uses:`, `? ` or `- **X**:` line of shell, script or Markdown
# text passes. The first other line ends the block and is read. Any other block-scalar header (`- |`, a key of other
# characters than letters, digits, `_`, `.` and `-`, an anchor or tag before
# the `|`, any `: |` or `: >` outside quotes and comments that this does not
# read as one) fails. So does a quoted scalar left open at the end of its
# line: libyaml-family parsers read a quoted scalar's next lines at any
# indent, so a `key: |` line inside one would hide the lines after it.
# A key split from its `:` across lines (`- {name: x, uses` then
# `  : actions/foo@v1}`, or a quoted key broken by an escaped line break) is
# not read here: libyaml-family parsers, GitHub's among them, reject it as a
# syntax error.
# Any 40-hex ref passes: text alone cannot tell a SHA from a branch
# named with 40 hex digits.
# Whole-line comments are skipped. A CRLF line end reads as LF. Any other
# CR, and any NEL, LS or PS (U+0085, U+2028, U+2029), fails anywhere in the
# file, comments and block text too: a YAML parser may break the line there,
# and this reads it as one line.
#
#   usage: scripts/check-action-pins.sh [<workflow>...]
#   (default: .github/workflows/*.yml and *.yaml)
#
# Exit 0 when every `uses:` is pinned; 1 when one is not; 2 when a file
# cannot be read, there are no files, or a line is in a shape this does not
# read (a `uses` line, a block-scalar header, an open quote, a line break
# inside a line).
#
# Tests: scripts/test/test_check_action_pins.sh.
set -euo pipefail
# Bytes, not characters: the same matches in every locale.
export LC_ALL=C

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
# The one shape read: indent, optional `- `, `uses:`, a value, a comment.
# No backslash in the value: in double quotes one can escape the closing
# quote and leave the scalar open.
line_re="^ *(- +)?uses: +([A-Za-z0-9./][^[:space:]\"'#\\]*|\"[^\"\\]*\"|'[^'\\]*')( +#.*)?$"
pinned_re='^[A-Za-z0-9_.-]+/[A-Za-z0-9_./-]+@[0-9a-f]{40}$'
# A block-scalar indicator where a value can start (after any anchors and
# tags), and the one header shape read: indent, `- `s, a plain key, `|`/`>`,
# indicators, then trailing spaces or tabs (a blank is a space or a tab in
# the C locale) and a comment.
scalar_re="(^[[:space:]]*(-[[:space:]]+)*|:[[:space:]]+)([!&][^[:space:]]*[[:space:]]+)*[|>]"
header_re='^( *(- +)*)[A-Za-z0-9_][A-Za-z0-9_.-]*: +[|>]([1-9][+-]?|[+-][1-9]?)?([[:blank:]]*|[[:blank:]]+#.*)$'

# Line breaks YAML may split a line on that bash `read` does not: CR (a
# trailing one is stripped first), and NEL, LS and PS as UTF-8 bytes.
breaks=($'\r' $'\xc2\x85' $'\xe2\x80\xa8' $'\xe2\x80\xa9')

# open_quote <line>: true when a quoted scalar starts on the line (a quote at
# a token's start: line start, or after a space, tab, `[`, `{`, `,` or `:`)
# and does not end on it. A ` #` outside quotes ends the line. Sets `bare`
# to the line without the text inside its quotes and without its comment.
open_quote() {
  local s=$1 i=0 c p=' ' q='' start=$' \t[{,:'
  bare=''
  while [ "$i" -lt "${#s}" ]; do
    c=${s:i:1}
    if [ -z "$q" ]; then
      [[ $c == '#' && $p == [[:space:]] ]] && return 1
      [[ $c == [\"\'] && $start == *"$p"* ]] && q=$c
      bare+=$c
    elif [ "$q" = '"' ] && [ "$c" = "\\" ]; then
      i=$((i + 1))
    elif [ "$c" = "$q" ]; then
      if [ "$q" = "'" ] && [ "${s:i+1:1}" = "'" ]; then i=$((i + 1)); else q='' bare+=$c; fi
    fi
    p=$c i=$((i + 1))
  done
  [ -n "$q" ]
}

unpinned=0 unparsed=0 count=0
for f in "$@"; do
  block=-1  # the column of the key whose block scalar is open, or -1
  if [ ! -r "$f" ] || [ -d "$f" ]; then
    echo "error: cannot read $f" >&2
    unparsed=1
    continue
  fi
  n=0
  while IFS= read -r line || [ -n "$line" ]; do
    n=$((n + 1))
    line=${line%$'\r'}
    for c in "${breaks[@]}"; do
      if [[ $line == *"$c"* ]]; then
        echo "error: $f:$n: a line break inside a line (CR, NEL, LS or PS), a shape this does not read (end each line with LF or CRLF): $line" >&2
        unparsed=1
        continue 2
      fi
    done
    if [ "$block" -ge 0 ]; then
      [[ $line =~ ^\ *$ || $line =~ ^\ {$((block + 1))} ]] && continue
      block=-1
    fi
    [[ $line =~ ^[[:space:]]*# ]] && continue
    for re in "${hidden_re[@]}"; do
      if [[ $line =~ $re ]]; then
        echo "error: $f:$n: a key that may be \`uses\` spelled another way (an explicit \`?\` key, an alias key or an escaped quoted key; write the key plainly): $line" >&2
        unparsed=1
        continue 2
      fi
    done
    if ! [[ $line =~ $key_re ]]; then
      # A `uses` line is read below: its shape (no backslash in the value)
      # ends every quote and opens no block scalar.
      bare=$line
      if [[ $line == *[\"\'#]* ]] && open_quote "$line"; then
        echo "error: $f:$n: a quoted value that does not end on its line (write it on one line, or as a block scalar): $line" >&2
        unparsed=1
      elif [[ $bare =~ $scalar_re ]]; then
        if [[ $line =~ $header_re ]]; then
          block=${#BASH_REMATCH[1]}
        else
          echo "error: $f:$n: a block-scalar header in a shape this does not read (write \`<key>: |\` or \`<key>: >\`): $line" >&2
          unparsed=1
        fi
      fi
      continue
    fi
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
