#!/usr/bin/env bash
# primary-dirty.sh — name what is wrong with the primary checkout: uncommitted files, a branch other than main, or
# node_modules links into a worktree.
#
#   usage: primary-dirty.sh [--max <n>]      (pr-sweep.sh and `just status` run it)
#
# The primary checkout never holds work (pr-protocol SKILL.md, "The primary checkout"). This script only reads.
#
#   exit 0, no output   clean, on AOS_BASE_BRANCH, and the link check (if set) passes
#   exit 1, 1-2 lines   PRIMARY|DIRTY|<primary>|branch=<b>|files=<n>|matches=<ref|no>|<path>,<path>,…[,+<k> more]
#                       PRIMARY|NODE_MODULES|<n> link(s) into a worktree|fix=<text>
#                       Each line shows only when it is a finding. DIRTY comes first.
#   exit 2, one line    PRIMARY|ERROR|<why>
#
# - `branch=` is the checked-out branch, or `detached@<sha>`. A branch other than AOS_BASE_BRANCH is a finding too.
# - `files=` counts `git status --porcelain` entries: tracked changes and untracked files that git does not ignore.
#   The line names the first `--max` (default 10) of them.
# - `matches=origin/<base>`: every named change already equals that ref (a modified file has its content there; a
#   deleted file is not there). That is the mark of a pull that wrote the files but did not move HEAD: the work is
#   already on main. `no`: some change is not on main, so it can be real work. Keep it until its owner is known.
#
# - NODE_MODULES (#62): an install in a worktree whose node_modules links to the primary's can rewrite the primary's
#   links to point into that tree. `git status` stays clean, and the links break when the tree is removed. When
#   AOS_PRIMARY_LINK_CHECK (a command, from .aos-pr-skills.env) is set, the script runs it with `bash -c` in the
#   primary, with AOS_PRIMARY set. The consumer repo writes the command. Its exit 0: no finding. Exit 1: a finding;
#   its stdout's first line is the number of links, and its next line is the fix (a first line that is not a
#   number counts as the fix, and <n> reads `?`). Any other exit is a broken check: the PRIMARY|ERROR line.
#   Unset: no check.
#
# The primary is AOS_PRIMARY, else the checkout that owns the git common dir of the current directory.
set -uo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
. "$(dirname "${BASH_SOURCE[0]}")/lib/aos-env.sh"
. "$(aos_env_file "$here")" || exit 2

max=10
while [ $# -gt 0 ]; do
  case "$1" in
    --max) [[ ${2:-} =~ ^[0-9]+$ ]] || { echo "PRIMARY|ERROR|--max needs a number"; exit 2; }; max=$2; shift 2 ;;
    *) echo "PRIMARY|ERROR|unknown argument: $1"; exit 2 ;;
  esac
done

base=${AOS_BASE_BRANCH:-main}
primary=${AOS_PRIMARY:-}
if [ -z "$primary" ]; then
  common=$(git rev-parse --path-format=absolute --git-common-dir 2>/dev/null) \
    || common=$(git -C "$here" rev-parse --path-format=absolute --git-common-dir 2>/dev/null) \
    || { echo "PRIMARY|ERROR|not in a git checkout"; exit 2; }
  [ "$(basename "$common")" = .git ] || { echo "PRIMARY|ERROR|no primary checkout (git dir $common)"; exit 2; }
  primary=$(dirname "$common")
fi
# --no-optional-locks: a plain `git status` can refresh the index under index.lock, a race with T3's pull there.
g() { git --no-optional-locks -C "$primary" "$@"; }

branch=$(g symbolic-ref --short -q HEAD) || branch="detached@$(g rev-parse --short HEAD 2>/dev/null)"
tmp=$(mktemp) || exit 2
trap 'rm -f "$tmp"' EXIT
g status --porcelain=v1 -z >"$tmp" 2>/dev/null || { echo "PRIMARY|ERROR|git status failed in $primary"; exit 2; }

# The paths, each once. A rename or copy entry carries its source as a second NUL field: both paths count. A path
# can show twice (a staged delete of a file still on disk is also untracked).
paths=()
declare -A seen=()
add() { [ -n "${seen[$1]:-}" ] || { seen[$1]=1; paths+=("$1"); }; }
while IFS= read -r -d '' entry; do
  add "${entry:3}"
  case "${entry:0:1}" in R | C) IFS= read -r -d '' src && add "$src" ;; esac
done <"$tmp"

# The link check (#62) runs before the clean exit: a clean tree can still hold links into a worktree.
links=""
if [ -n "${AOS_PRIMARY_LINK_CHECK:-}" ]; then
  out=$(cd "$primary" && AOS_PRIMARY="$primary" bash -c "$AOS_PRIMARY_LINK_CHECK" 2>/dev/null </dev/null)
  rc=$?
  case "$rc" in
    0) ;;
    1)
      n=$(printf '%s\n' "$out" | sed -n 1p | tr -d '[:space:]')
      if [[ $n =~ ^[0-9]+$ ]]; then fix=$(printf '%s\n' "$out" | sed -n '2,$p' | sed '/^[[:space:]]*$/d' | head -n 1)
      else n="?"; fix=$(printf '%s\n' "$out" | sed '/^[[:space:]]*$/d' | head -n 1); fi
      fix=$(printf '%s' "$fix" | tr '|' '/' | tr -s '[:space:]' ' ' | sed 's/^ //; s/ $//')
      links="PRIMARY|NODE_MODULES|$n link(s) into a worktree|fix=${fix:-none}"
      ;;
    *)
      first=$(printf '%s\n' "$out" | sed '/^[[:space:]]*$/d' | head -n 1 | tr '|' '/')
      echo "PRIMARY|ERROR|AOS_PRIMARY_LINK_CHECK exited $rc${first:+: $first}"
      exit 2
      ;;
  esac
fi

if [ "${#paths[@]}" -eq 0 ] && [ "$branch" = "$base" ]; then
  [ -z "$links" ] && exit 0
  echo "$links"
  exit 1
fi

# matches: does each changed path already hold origin/<base>'s content?
ref="origin/$base"
matches=no
if [ "${#paths[@]}" -gt 0 ] && g rev-parse -q --verify "$ref^{commit}" >/dev/null; then
  matches=$ref
  for p in "${paths[@]}"; do
    want=$(g rev-parse -q --verify "$ref:$p" 2>/dev/null) || want=""
    if [ -f "$primary/$p" ] || [ -L "$primary/$p" ]; then
      have=$(g hash-object -- "$p" 2>/dev/null) || have="?"
    elif [ -e "$primary/$p" ]; then
      have="dir"  # an untracked directory: never a match
    else
      have=""
    fi
    [ "$have" = "$want" ] || { matches=no; break; }
  done
fi

names=$(printf '%s\n' "${paths[@]:0:$max}" | paste -sd, -)
more=$((${#paths[@]} - max))
[ "$more" -gt 0 ] && names="${names:+$names,}+$more more"  # --max 0: no leading comma
echo "PRIMARY|DIRTY|$primary|branch=$branch|files=${#paths[@]}|matches=$matches|$names"
[ -z "$links" ] || echo "$links"
exit 1
