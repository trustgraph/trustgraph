#!/usr/bin/env bash
# Create a worktree at <primary>/<AOS_WORKTREE_ROOT>/<slug>, then prepare it.
#
#   usage: create-worktree.sh <name> [--branch <name>] [--base <ref>] [--detach] [--repo <path>]
#
#   exit 0  created and prepared; prints the worktree path on the last line
#   exit 1  created, but the repo's hook failed; the tree is kept, and the
#           warning says how to finish or remove it
#   exit 2  usage, or any refusal (path exists, bad base, git failed)
#
# <name> may be a branch name such as `pr/foo`. The slug is <name> in
# lowercase, each run of other characters than [a-z0-9] turned into `-`,
# trimmed of `-`. The branch is --branch, else <name>:
#   - a local branch is checked out as it is;
#   - a branch only on origin gets a local branch that tracks it; when
#     origin cannot be reached, the last fetched origin/<branch> serves;
#   - a new branch starts at --base and tracks nothing, so a bare `git push`
#     never aims at the base branch.
# --base with an existing branch is refused: the base would be ignored.
# --detach makes a branchless tree at --base (a reviewer's, at a PR head sha).
#
# The base defaults to `origin/<AOS_BASE_BRANCH>`, fetched first. A failed
# fetch warns and goes on, so an offline box can still cut a tree.
#
# `prepare-worktree.sh`, beside this script, then runs the repo's
# `AOS_WORKTREE_HOOK` in the tree. Its output goes to stderr, and so does a
# `T3|rename` line from `t3-thread.py start`.
set -uo pipefail

die() { echo "create-worktree: $*" >&2; exit 2; }
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"

. "$(dirname "${BASH_SOURCE[0]}")/lib/aos-env.sh"
. "$(aos_env_file "$HERE")" || die "cannot read .aos-pr-skills.env"

NAME=""
BRANCH=""
BASE=""
DETACH=0
REPO="$(pwd)"
while [ $# -gt 0 ]; do
    case "$1" in
        --branch) [ -n "${2:-}" ] || die "--branch needs a name"; BRANCH="$2"; shift 2 ;;
        --base) [ -n "${2:-}" ] || die "--base needs a ref"; BASE="$2"; shift 2 ;;
        --detach) DETACH=1; shift ;;
        --repo) [ -n "${2:-}" ] || die "--repo needs a path"; REPO="$2"; shift 2 ;;
        -h|--help) sed -n '2,4p' "$0"; exit 0 ;;
        -*) die "unknown option: $1 (--branch, --base, --detach, --repo, -h)" ;;
        *) [ -z "$NAME" ] || die "one name only, got '$NAME' and '$1'"; NAME="$1"; shift ;;
    esac
done
[ -n "$NAME" ] || die "usage: create-worktree.sh <name> [--branch <name>] [--base <ref>] [--detach] [--repo <path>]"
SLUG="$(printf '%s' "$NAME" | tr '[:upper:]' '[:lower:]' | sed -E 's/[^a-z0-9]+/-/g; s/^-+//; s/-+$//')"
[ -n "$SLUG" ] || die "name '$NAME' gives an empty slug"
[ "$DETACH" = 0 ] || [ -z "$BRANCH" ] || die "--detach and --branch are exclusive"

# The primary checkout, even when called from inside a worktree: worktrees
# never nest under each other.
COMMON="$(git -C "$REPO" rev-parse --path-format=absolute --git-common-dir 2>/dev/null)" \
    || die "$REPO is not a git checkout"
PRIMARY="$(dirname "$COMMON")"
DEST="$PRIMARY/$AOS_WORKTREE_ROOT/$SLUG"
[ ! -e "$DEST" ] && [ ! -L "$DEST" ] || die "$DEST already exists"

# The base, fetched first, and resolved where the caller stands, so a
# relative ref (HEAD) names the caller's commit.
base_sha() {
    git -C "$PRIMARY" fetch -q origin "$AOS_BASE_BRANCH" || echo "create-worktree: fetch failed; using the local ${BASE:-origin/$AOS_BASE_BRANCH}" >&2
    git -C "$REPO" rev-parse --verify -q "${BASE:-origin/$AOS_BASE_BRANCH}^{commit}" || die "base '${BASE:-origin/$AOS_BASE_BRANCH}' is not a commit"
}
# The branch exists here or on origin, so --base would be ignored.
no_base() { [ -z "$BASE" ] || die "branch '$BRANCH' already exists, so --base '$BASE' would be ignored"; }

if [ "$DETACH" = 1 ]; then
    SHA="$(base_sha)" || exit 2
    git -C "$PRIMARY" worktree add -q --detach "$DEST" "$SHA" || exit 2
else
    BRANCH="${BRANCH:-$NAME}"
    git -C "$PRIMARY" check-ref-format --branch "$BRANCH" >/dev/null 2>&1 || die "'$BRANCH' is not a valid branch name"
    if git -C "$PRIMARY" show-ref --verify -q "refs/heads/$BRANCH"; then
        no_base
        git -C "$PRIMARY" worktree add -q "$DEST" "$BRANCH" || exit 2
    elif git -C "$PRIMARY" fetch -q origin "+refs/heads/$BRANCH:refs/remotes/origin/$BRANCH" 2>/dev/null; then
        no_base
        git -C "$PRIMARY" worktree add -q --track -b "$BRANCH" "$DEST" "origin/$BRANCH" || exit 2
    else
        # Exit 2 is origin answering that it has no such branch. Any other
        # failure leaves the question open, so the last fetched copy serves.
        git -C "$PRIMARY" ls-remote -q --exit-code origin "refs/heads/$BRANCH" >/dev/null 2>&1
        ls_rc=$?
        if [ "$ls_rc" != 2 ] && git -C "$PRIMARY" show-ref --verify -q "refs/remotes/origin/$BRANCH"; then
            no_base
            echo "create-worktree: cannot reach origin; '$BRANCH' tracks the last fetched origin/$BRANCH" >&2
            git -C "$PRIMARY" worktree add -q --track -b "$BRANCH" "$DEST" "origin/$BRANCH" || exit 2
        else
            [ "$ls_rc" = 2 ] || echo "create-worktree: cannot reach origin to check for '$BRANCH'; if it exists there, this branch will not push" >&2
            SHA="$(base_sha)" || exit 2
            git -C "$PRIMARY" worktree add -q --no-track -b "$BRANCH" "$DEST" "$SHA" || exit 2
        fi
    fi
fi

# New work in this thread: the T3| line that takes the done mark off its
# title goes to stderr, because the last stdout line is the path.
"$HERE/t3-thread.py" start >&2 2>/dev/null

if ! "$HERE/prepare-worktree.sh" --primary "$PRIMARY" "$DEST" >&2; then
    echo "create-worktree: $DEST is not ready. Finish it: cd $DEST && $HERE/prepare-worktree.sh" >&2
    echo "create-worktree: or remove it: git worktree remove --force $DEST" >&2
    exit 1
fi
echo "$DEST"
