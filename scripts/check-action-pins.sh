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
# indicators allowed, then only spaces or tabs and a `# comment`) that is
# blank or more indented than the key's own column. So a `uses:`, `? ` or
# `- **X**:` line of shell, script or Markdown text passes. The first other line ends the block and is read. Any other block-scalar header (`- |`, a key of other
# characters than letters, digits, `_`, `.` and `-`, an anchor or tag before
# the `|`, any `: |` or `: >` outside quotes and comments that this does not
# read as one) fails. So does a quoted scalar left open at the end of its
# line: libyaml-family parsers read a quoted scalar's next lines at any
# indent, so a `key: |` line inside one would hide the lines after it. A
# quote opens one only where a node starts (after the indent, a `- `, `? `
# or `: `, an anchor, tag or alias, or a `[`, `{` or `,` in a flow
# collection):
# inside a plain key or value (`it 'x`, `a 'b: "c'`) it is text. A flow
# collection left open at its line's end fails.
# Anchors, tags, aliases and explicit keys are not supported inside flow
# collections: any `&`, `!` or `?` outside quotes in a `[...]` or `{...}`
# fails, and so does a `*` where a node starts (after the `[`, `{`, `,` or
# `: `, and any blanks): `[x, &a]`, `[!a,b] "x`, `{?'y}`, `[*a:'y]`. Parsers
# differ on where those end or whether a quote after them starts a scalar,
# and libyaml reads a `:` right after an alias there as a value indicator.
# `"a?b"`, `'&x'`, `['*']` and a `*` inside a plain scalar (`[release/*]`)
# pass. Outside a flow collection, an anchor, tag or alias (up to its blank)
# fails when it holds a quote (`!a'x`), or a `?` or `:` before its end
# (`&a?x 'y`, `*a:x 'y`): libyaml ends an anchor or alias there and starts a
# plain scalar, so a quote after the blank is text.
# A key split from its `:` across lines (`- {name: x, uses` then
# `  : actions/foo@v1}`, or a quoted key broken by an escaped line break) is
# not read here: libyaml-family parsers, GitHub's among them, reject it as a
# syntax error.
# Any 40-hex ref passes: text alone cannot tell a SHA from a branch
# named with 40 hex digits.
# Whole-line comments are skipped. A CRLF line end reads as LF. Any other
# CR, and any NEL, LS or PS (U+0085, U+2028, U+2029), fails anywhere in the
# file, comments and block text too: a YAML parser may break the line there,
# and this reads it as one line. A NUL byte or a UTF-16 or UTF-32
# byte-order mark fails the file (bash `read` drops NULs); a UTF-8 one is
# read at the file's start and fails anywhere else.
# Known false fails (exit 2 on valid YAML): a plain scalar's next line that
# starts with `|` or `>`, a tab before a header's `|` (`run:\t|`), a CR
# before a header's trailing blank, a `?` in a plain scalar in a flow
# collection (`[a?b]`), a tag holding `?` or `:` (`!<tag:yaml.org,2002:str>`),
# an alias in a flow collection (`[*a, *b]`).
#
#   usage: scripts/check-action-pins.sh [<workflow>...]
#   (default: .github/workflows/*.yml and *.yaml)
#
# Exit 0 when every `uses:` is pinned; 1 when one is not; 2 when a file
# cannot be read, there are no files, or a line is in a shape this does not
# read (a `uses` line, a block-scalar header, an open quote or flow
# collection, an anchor, tag or `?` in a flow collection or an alias at a
# node's start there, an anchor, tag or alias holding a quote, `?` or `:`, a
# line break inside a line, an encoding).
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
header_re='^( *(- +)*)[A-Za-z0-9_][A-Za-z0-9_.-]*: +[|>]([1-9][+-]?|[+-][1-9]?)?[[:blank:]]*(#.*)?$'

# Line breaks YAML may split a line on that bash `read` does not: CR (a
# trailing one is stripped first), and NEL, LS and PS as UTF-8 bytes.
breaks=($'\r' $'\xc2\x85' $'\xe2\x80\xa8' $'\xe2\x80\xa9')

# scan <line>: read a line outside a block scalar as YAML does, and set
# `left` to what it leaves open at its end: `'` or `"` (a quoted scalar),
# `[` (a flow collection), or `!` for a `&`, `!` or `?` outside quotes in a
# flow collection or a `*` at a node start there, or an anchor, tag or alias
# that holds a quote, or a `?` or `:` before its end (parsers differ on where
# those end); else empty. A quote opens a scalar only where a node starts:
# after the indent, a `- `, `? ` or `: ` indicator, a `--- ` marker, an
# anchor, tag or alias and a blank, a `:` right after a quoted scalar, or,
# in a flow collection, after `[`, `{` or `,`.
# Inside a plain scalar, a key or a value, a quote is text. A ` #` outside
# quotes ends the line. Sets `bare` to the line without the text inside its
# quotes and without its comment.
scan() {
  local s=$1 i=0 c n p=' ' q='' st=node flow=0 w
  bare='' left=''
  case $s in --- | ... | ---[[:blank:]]* | ...[[:blank:]]*) bare=${s:0:3} i=3 ;; esac
  while [ "$i" -lt "${#s}" ]; do
    c=${s:i:1} n=${s:i+1:1}
    if [ -n "$q" ]; then
      if [ "$q" = '"' ] && [ "$c" = "\\" ]; then
        i=$((i + 1))
      elif [ "$c" = "$q" ]; then
        if [ "$q" = "'" ] && [ "$n" = "'" ]; then i=$((i + 1)); else q='' st=after bare+=$c; fi
      fi
      p=$c i=$((i + 1))
      continue
    fi
    [[ $c == '#' && $p == [[:blank:]] ]] && break
    # Anchors, tags and explicit keys are not read in a flow collection
    # (an alias, only at a node start: below).
    if [ "$flow" -gt 0 ] && [[ $c == [\&!?] ]]; then left='!'; return; fi
    bare+=$c
    # st: node (a node may start here), plain (in a plain scalar), prop
    # (in an anchor, tag or alias), after (after a quoted scalar or a flow
    # collection).
    if [[ $c == [[:blank:]] ]]; then
      [ "$st" != prop ] || st=node
    elif [ "$flow" -gt 0 ] && [[ $c == [],\}] ]]; then
      if [ "$c" = , ]; then st=node; else flow=$((flow - 1)) st=after; fi
    elif [ "$st" = prop ]; then
      :
    elif [ "$c" = : ] && [[ $st == after || -z $n || $n == [[:blank:]] ]]; then
      st=node
    elif [ "$st" = node ]; then
      case $c in
        \" | \') q=$c ;;
        [\[\{]) flow=$((flow + 1)) ;;
        [\&!*])
          # An alias at a node start in a flow collection (`&` and `!` fail
          # there above): libyaml ends it at a `:` and reads that `:` as a
          # value indicator, blank or not, so `[*a:'y]` opens a quote.
          if [ "$flow" -gt 0 ]; then left='!'; return; fi
          # Outside one: a quote, or a `?` or `:` before the word's end,
          # where libyaml ends an anchor or alias and starts a plain scalar
          # (`&a?x 'y`, `*a:'y`).
          w=${s:i} w=${w%%[[:blank:]]*}
          if [[ $w == *[\"\']* || $w == *[?:]?* ]]; then left='!'; return; fi
          st=prop ;;
        [-?]) [[ -z $n || $n == [[:blank:]] ]] || st=plain ;;
        *) st=plain ;;
      esac
    elif [ "$st" = after ]; then
      st=plain
    fi
    p=$c i=$((i + 1))
  done
  if [ -n "$q" ]; then left=$q; elif [ "$flow" -gt 0 ]; then left='['; fi
}

unpinned=0 unparsed=0 count=0
for f in "$@"; do
  block=-1  # the column of the key whose block scalar is open, or -1
  if [ ! -r "$f" ] || [ -d "$f" ]; then
    echo "error: cannot read $f" >&2
    unparsed=1
    continue
  fi
  # bash `read` drops NUL bytes, so a UTF-16 or UTF-32 file would read as
  # other text: a NUL or a UTF-16 or UTF-32 byte-order mark fails.
  bom=$(od -An -tx1 -N4 "$f" | tr -d ' \n')
  case $bom in feff* | fffe* | 0000feff) bom=x ;; esac
  # shellcheck disable=SC2094 # both only read the file
  if [ "$bom" = x ] || ! tr -d '\000' < "$f" | cmp -s - "$f"; then
    echo "error: $f: a NUL byte or a UTF-16 or UTF-32 byte-order mark, an encoding this does not read (save the file as UTF-8)" >&2
    unparsed=1
    continue
  fi
  n=0
  while IFS= read -r line || [ -n "$line" ]; do
    n=$((n + 1))
    line=${line%$'\r'}
    # A UTF-8 byte-order mark is read at the file's start, and fails
    # anywhere else: YAML 1.2 allows one at any document's start.
    [ "$n" != 1 ] || line=${line#$'\xef\xbb\xbf'}
    if [[ $line == *$'\xef\xbb\xbf'* ]]; then
      echo "error: $f:$n: a byte-order mark (U+FEFF) after the file's start, a shape this does not read: $line" >&2
      unparsed=1
      continue
    fi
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
      bare=$line left=''
      [[ $line != *[\"\'#[\{]* ]] || scan "$line"
      if [ "$left" = '!' ]; then
        echo "error: $f:$n: an anchor, tag or explicit key (\`&\`, \`!\` or \`?\` outside quotes) or an alias at a node's start (\`*\`) in a flow collection, or an anchor or tag with a quote in it or a \`?\` or \`:\` before its end (an alias too), a shape this does not read: $line" >&2
        unparsed=1
      elif [ "$left" = '[' ]; then
        echo "error: $f:$n: a flow collection (\`[...]\` or \`{...}\`) that does not end on its line (write it on one line): $line" >&2
        unparsed=1
      elif [ -n "$left" ]; then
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
