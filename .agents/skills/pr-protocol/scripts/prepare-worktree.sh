#!/usr/bin/env bash
# Prepare a worktree that git or a harness has just added: run the repo's hook in it.
#
#   usage: prepare-worktree.sh [--primary <checkout>] [<worktree>]
#
#   exit 0  prepared, or nothing to do (no hook, or the primary checkout itself)
#   exit 1  the hook failed: the tree is not ready; its warning says what to run
#   exit 2  usage, or a refusal (not a worktree root, --primary is not the primary)
#
# `create-worktree.sh` runs it on each tree it cuts. A harness that makes
# its own trees runs it inside the new tree; `--primary` is optional, because
# git finds the primary checkout (references/install.md, "Set up T3 worktrees").
#
# <worktree> defaults to the current directory. --primary defaults to the
# checkout that owns the tree's git common dir. Any other --primary is
# refused: another repo's checkout, or a linked worktree of this one.
#
# The primary checkout itself is left alone.
#
# When `.aos-pr-skills.env` sets `AOS_WORKTREE_HOOK`, that command runs through
# `bash -c` with the tree root as its working directory, and with
# AOS_PRIMARY (the primary checkout) and AOS_WORKTREE (the tree root) in its
# environment. It is the repo's own step: local files (`worktree-link.sh`,
# beside this script), a dev stack, an index build. This script links and
# copies nothing itself. A hook that needs a slug takes the tree's
# directory name.
set -uo pipefail

die() { echo "prepare-worktree: $*" >&2; exit 2; }
warn() { echo "prepare-worktree: $*" >&2; }
# The physical absolute path of an existing directory.
absdir() { (cd "$1" 2>/dev/null && pwd -P); }

AOS_WORKTREE_HOOK=""
. "$(dirname "${BASH_SOURCE[0]}")/lib/aos-env.sh"
. "$(aos_env_file "$(dirname "${BASH_SOURCE[0]}")")" || die "cannot read .aos-pr-skills.env"

PRIMARY=""
TREE=""
while [ $# -gt 0 ]; do
    case "$1" in
        --primary) [ -n "${2:-}" ] || die "--primary needs a path"; PRIMARY="$2"; shift 2 ;;
        -h|--help) sed -n '2,4p' "$0"; exit 0 ;;
        -*) die "unknown option: $1 (--primary, -h)" ;;
        *) [ -z "$TREE" ] || die "one worktree only, got '$TREE' and '$1'"; TREE="$1"; shift ;;
    esac
done

TREE_ARG="${TREE:-.}"
TREE="$(absdir "$TREE_ARG")" || die "worktree '$TREE_ARG' is not a directory"
TOP="$(git -C "$TREE" rev-parse --show-toplevel 2>/dev/null)" || die "$TREE is not a git checkout"
[ "$(absdir "$TOP")" = "$TREE" ] || die "$TREE is not the root of its checkout ($TOP is)"
COMMON="$(absdir "$(git -C "$TREE" rev-parse --path-format=absolute --git-common-dir)")" \
    || die "cannot read the git dir of $TREE"
OWNER="$(absdir "$(dirname "$COMMON")")" || die "the checkout that owns $COMMON is gone"

if [ -z "$PRIMARY" ]; then
    PRIMARY="$OWNER"
else
    PRIMARY_ARG="$PRIMARY"
    PRIMARY="$(absdir "$PRIMARY_ARG")" || die "--primary '$PRIMARY_ARG' is not a directory"
    PRIMARY_COMMON="$(git -C "$PRIMARY" rev-parse --path-format=absolute --git-common-dir 2>/dev/null)" \
        || die "--primary $PRIMARY is not a git checkout"
    [ "$(absdir "$PRIMARY_COMMON")" = "$COMMON" ] \
        || die "--primary $PRIMARY is not the checkout $TREE was added from ($OWNER is)"
    [ "$PRIMARY" = "$OWNER" ] || die "--primary $PRIMARY is a linked worktree; the primary checkout is $OWNER"
fi

# The hook names a tree by its directory, so in the primary it would
# overwrite the primary's own record.
if [ "$TREE" = "$OWNER" ]; then
    warn "$TREE is the primary checkout, not a worktree; nothing to prepare"
    exit 0
fi

[ -n "$AOS_WORKTREE_HOOK" ] || exit 0
(cd "$TREE" && AOS_PRIMARY="$PRIMARY" AOS_WORKTREE="$TREE" bash -c "$AOS_WORKTREE_HOOK") && exit 0
warn "AOS_WORKTREE_HOOK failed: $AOS_WORKTREE_HOOK; $TREE is not ready"
exit 1
