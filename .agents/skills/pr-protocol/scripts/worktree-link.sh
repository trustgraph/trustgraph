#!/usr/bin/env bash
# Link the primary checkout's untracked local files into a worktree.
#
#   usage: worktree-link.sh <pattern>...
#
#   exit 0  done (a name already in the tree is skipped)
#   exit 1  a link could not be made
#   exit 2  usage, or not in a worktree
#
# Only a repo's AOS_WORKTREE_HOOK calls it (references/install.md, "Set up
# T3 worktrees"). Each pattern is a glob over the primary's top level, for
# example `CLAUDE.local.md` or '*.env' (quote it). `*` matches
# dotfiles too. For each untracked file that matches, the tree gets a
# symlink to the primary's file. Tracked files, directories, and any name
# already in the tree (a dangling link too) are skipped. Every tree gets the
# links, inside the primary or not.
#
# The primary and the tree come from AOS_PRIMARY and AOS_WORKTREE, which
# prepare-worktree.sh exports to the hook. Else the tree is the checkout at
# the current directory, and the primary is the checkout that owns its git
# common dir.
set -uo pipefail
shopt -s nullglob dotglob

die() { echo "worktree-link: $*" >&2; exit 2; }

[ $# -gt 0 ] || die "usage: worktree-link.sh <pattern>..."
case "$1" in -h|--help) sed -n '2,4p' "$0"; exit 0 ;; esac
for pattern in "$@"; do
    case "$pattern" in */*) die "pattern '$pattern' must name the top level only" ;; esac
done

TREE="${AOS_WORKTREE:-$(git rev-parse --show-toplevel 2>/dev/null)}" || die "not in a git checkout"
if [ -z "${AOS_PRIMARY:-}" ]; then
    COMMON="$(git -C "$TREE" rev-parse --path-format=absolute --git-common-dir 2>/dev/null)" || die "$TREE is not a git checkout"
    AOS_PRIMARY="$(dirname "$COMMON")"
fi
PRIMARY="$AOS_PRIMARY"
[ -d "$TREE" ] && [ -d "$PRIMARY" ] || die "cannot find the tree ($TREE) or the primary ($PRIMARY)"
# The primary checkout itself has the files already.
[ "$(cd "$TREE" && pwd -P)" != "$(cd "$PRIMARY" && pwd -P)" ] || exit 0

rc=0
for pattern in "$@"; do
    # Unquoted on purpose: the pattern is a glob.
    for f in "$PRIMARY"/$pattern; do
        name="${f##*/}"
        [ -f "$f" ] || continue
        [ -e "$TREE/$name" ] || [ -L "$TREE/$name" ] && continue
        [ -z "$(git -C "$PRIMARY" ls-files -- ":(literal)$name")" ] || continue
        ln -s "$f" "$TREE/$name" || { echo "worktree-link: could not link $name" >&2; rc=1; }
    done
done
exit "$rc"
