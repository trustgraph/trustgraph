#!/usr/bin/env bash
# Generate a review package for one PR round: commit list, stat summary, and
# the net diff with extended context, written to a file the review subagent
# reads in one call — the dispatcher never holds the diff in context.
# Adapted from superpowers review-package.
#
# Diff is merge-base..head, so multi-commit rounds stay intact and a re-run
# after fixes gets a distinct fresh file named by its range.
#
# `--since <sha>` diffs from that sha instead of the merge-base: a FIX round's
# package is the fix, not the PR again. Round 1 reads the whole change; every
# round after it reads what moved since the head its verdict cited. Without
# this every round hands a fresh reviewer the entire PR, so the ninth round
# re-reads the first eight and finds new territory each time — measured on
# #1530, nine rounds, six of them on one class.
#
# THIS IS THE HOME OF THE `--since` RULE. The pr-review-owner skill names
# the flag as a step and points here; nothing else restates it — so it is
# stated here in full:
#
#   * the diff runs from <sha> instead of the merge-base;
#   * the bound STEPS UP over a bring-forward that sits DIRECTLY on it — a
#     two-parent merge whose first parent is the bound and whose second is
#     on the base — so a round is not handed the PRs that landed in
#     between. This is the cheap case: after the step, base..head holds no
#     merge, and the ordinary two-point diff is exact;
#   * a bring-forward that does NOT sit directly on the bound — a branch
#     commit before it, one after it, or both, the everyday shape once a
#     PR outlives one reopen — falls to the general rule instead: the
#     package becomes the AUTHORED delta. Every non-merge commit in
#     base..head is diffed on its own, EXCLUDING everything already on
#     the base (`git rev-list --no-merges base..head ^"$BASE"`) —
#     excluding by name, not by walking first-parent only, because a
#     first-parent-only walk also drops any OTHER merge's own
#     second-parent content (an implementer's own side-branch merge), and
#     excluding only the DETECTED bring-forward's own second parent still
#     misses the base's work reachable through a DIFFERENT merge — a side
#     branch that had itself merged a newer base rather than rebasing, the
#     shape a branch under a live claim produces. `^"$BASE"` catches
#     both, in one exclusion: every detected bring-forward's second parent
#     is by definition an ancestor of the same base (that
#     ancestry is the shape test below), so it needs no exclusion of its
#     own. Each bring-forward gets a "Resolution" section from `bf_replay_diff`
#     below, printed only when it is non-empty, else one line saying the
#     merge carries nothing. The base's landed work never reaches the
#     package this way, however many merges carry it and whatever order the
#     fix commits fall in — the stepped case above is this rule's special
#     case, kept because it is cheap and the plain two-point diff it
#     produces is easier to read;
#   * NEITHER case may step over a bring-forward, nor report it as empty,
#     on `--cc` alone (#2407 row 44). `git diff-tree --cc` lists only the
#     paths whose result differs from BOTH parents: a conflicted file
#     resolved by taking one side WHOLE — `git checkout --ours -- <path>`,
#     an everyday resolution — is identical to that parent, so it drops out
#     of `--cc` entirely even though the OTHER parent's conflicting change
#     was discarded. `bf_replay_diff` below replays the merge with `git
#     merge-tree --write-tree` (the same technique `resolution-verify.sh`
#     uses, and for the same reason) and diffs THAT tree against the merge's
#     own, so a hand edit shows wherever it landed. The stepping loop treats
#     a bring-forward as safe to consume into `base` only when this replay
#     diff is empty — a merge that carries a hand edit is never stepped
#     over, so it stays in range and gets its own Resolution section
#     instead of silently vanishing;
#   * the authored delta is a REPLAY of those commits, not the range's net
#     diff: a hunk two authored commits both touch prints twice, once per
#     commit, and a later commit or resolution that reverts an earlier
#     authored change still shows that change as authored. This is the
#     right presentation for a reviewer reading a round's actual commits,
#     not a two-point diff's cancellation of them;
#   * it REFUSES an empty value, a sha that does not resolve, a sha the head
#     does not descend from, and a range with nothing in it — including an
#     authored delta that is empty only because every one of its commits is
#     ALSO already an ancestor of the base (the branch landed, or its
#     work landed through another PR): that is reported as "already on
#     <base>", not written as an empty package a reader could mistake for
#     nothing to review.
#
# THE BASE IS THE PR'S OWN `baseRefName`, read from the forge, or `--base
# <ref>` where the caller already knows it. Bounding on `main` regardless is
# how a stacked PR's package came back seven commits wide, sweeping in a
# sibling PR's work and a regenerated inventory — silently wrong in the
# over-including direction, and every round on such a branch pays it. An
# unreadable `baseRefName` REFUSES; there is no fallback, because the
# fallback is the defect.
#
# Usage: review-package.sh [--since <sha>] [--base <ref>] <pr> [HEAD] [OUTFILE]
# HEAD defaults to the PR's current head. Fetches the PR ref first.
set -euo pipefail

# The size at which a package stops being one round. Denominator: the -U10
# diff of each of the last 40 PRs to land on main — median 33,984 bytes, p90
# 68,157, max 123,685, and 2 of the 40 over this line. #1530's round 9 printed
# 295,626.
LARGE_PACKAGE=100000

# `git merge-tree --write-tree` (the replay `bf_replay_diff` below runs)
# needs git 2.38+. Checked lazily — only a caller whose range actually holds
# a two-parent merge on the base ever needs it — and once per run.
_merge_tree_checked=""
require_merge_tree() {
  [ -n "$_merge_tree_checked" ] && return 0
  local v maj min
  v=$(git --version | sed -n 's/^git version \([0-9]*\)\.\([0-9]*\).*/\1.\2/p')
  maj=${v%%.*}; min=${v#*.}
  { [ "${maj:-0}" -gt 2 ] || { [ "${maj:-0}" -eq 2 ] && [ "${min:-0}" -ge 38 ]; }; } \
    || { echo "git merge-tree has no --write-tree here ($(git --version)) — a bring-forward replay needs git 2.38+" >&2; exit 2; }
  _merge_tree_checked=1
}

# THE REPLAY, NOT `--cc`. `git diff-tree --cc` lists only the paths whose
# result differs from BOTH parents, so a conflict resolved by taking one
# side whole — or an unconflicted file quietly reverted to one side — drops
# out of it silently, even though it is a genuine hand edit (#2407 row 44).
# `git merge-tree --write-tree` replays the merge exactly as git would have
# made it, conflict markers and all; diffing THAT tree against the merge's
# own tree is every hand edit, whichever parent it happened to land on —
# the same technique `resolution-verify.sh` uses, for the same reason.
bf_replay_diff() {  # bf_replay_diff <merge> -> the hand-edit diff on stdout
  require_merge_tree
  local m=$1 p1 p2 out rc auto err
  p1=$(git rev-parse "${m}^1") && p2=$(git rev-parse "${m}^2") \
    || { echo "cannot read the parents of $m" >&2; exit 2; }
  # -z: every field NUL-ended and no path C-quoted; the first is the tree id.
  # stderr goes to its own file, so a warning cannot become the tree id.
  err=$(mktemp) || { echo "cannot make a temp file" >&2; exit 2; }
  out=$(git merge-tree --write-tree -z --name-only "$p1" "$p2" 2>"$err" | tr '\0' '\n'); rc=$?
  if [ "$rc" -gt 1 ]; then
    echo "git merge-tree failed ($rc) on $m: $(head -n 1 "$err")" >&2
    rm -f "$err"; exit 2
  fi
  rm -f "$err"
  auto=${out%%$'\n'*}
  # The first line is documented as the written tree's id, but nothing
  # stops a caller from feeding it straight to `git diff` unread — verify
  # it names a real tree before it becomes a revision argument.
  git rev-parse --verify --quiet "${auto}^{tree}" >/dev/null \
    || { echo "git merge-tree returned an unreadable tree id for $m: '$auto'" >&2; exit 2; }
  git diff --no-renames -U10 "$auto" "${m}^{tree}"
}

since=""; base_in=""
# `mapfile`/`readarray` are bash4+; macOS ships bash 3.2, so the positionals
# are collected by hand and restored with `set --`.
pos=()
while [ $# -gt 0 ]; do
  case "$1" in
    # An EMPTY value is the bare flag, not "no flag": `--since "$LAST_HEAD"`
    # with the variable unset would otherwise fall back to the whole PR
    # silently, reinstating what the flag exists to prevent.
    --since) [ $# -ge 2 ] && [ -n "$2" ] || { echo "--since needs a sha" >&2; exit 2; }
             since=$2; shift 2 ;;
    --base)  [ $# -ge 2 ] && [ -n "$2" ] || { echo "--base needs a ref" >&2; exit 2; }
             base_in=$2; shift 2 ;;
    -*) echo "unknown flag: $1" >&2; exit 2 ;;
    *) pos+=("$1"); shift ;;
  esac
done
set -- ${pos[@]+"${pos[@]}"}

[ $# -ge 1 ] && [ $# -le 3 ] || { echo "usage: review-package.sh [--since <sha>] [--base <ref>] <pr> [HEAD] [OUTFILE]" >&2; exit 2; }
pr=$1

if [ -n "$base_in" ]; then
  base_branch=${base_in#origin/}
else
  base_branch="$(gh pr view "$pr" --json baseRefName --jq .baseRefName 2>/dev/null)" || base_branch=""
  [ -n "$base_branch" ] \
    || { echo "cannot read PR #${pr}'s baseRefName from the forge — pass --base <ref>" >&2; exit 2; }
fi
BASE="origin/${base_branch}"

git fetch -q origin "+pull/${pr}/head:refs/aos-review/${pr}" "$base_branch"
head=${2:-$(git rev-parse "refs/aos-review/${pr}")}
git rev-parse --verify --quiet "$head" >/dev/null || { echo "bad HEAD: $head" >&2; exit 2; }
if [ -n "$since" ]; then
  git rev-parse --verify --quiet "$since" >/dev/null || { echo "bad --since: $since" >&2; exit 2; }
  base=$(git rev-parse "$since")
  # A --since the head does not descend from names no range a reviewer can
  # act on. Two ways to get there: a sha off this branch entirely (the base,
  # which has moved on), or a rewritten branch, where the head the last
  # verdict cited is orphaned. REFUSE either way rather than diff across the
  # fork; the caller passes the head its own verdict cited, or no flag.
  git merge-base --is-ancestor "$base" "$head" || {
    echo "--since $since is not an ancestor of $head: no range to review." >&2
    echo "  pass the head your last verdict cited, or drop --since" >&2
    exit 2; }
  # THE BRING-FORWARD. `gh pr update-branch` merges the base OVER the signed-off
  # head, so that head — the one the last verdict cited, and so the one this
  # flag is given — lands inside the range along with every PR that landed in
  # between. Measured on #1704: 6 of the 7 commits and 43,505 of the bytes
  # were other people's landed work, against a branch delta of nothing.
  #
  # The merge's FIRST parent is the signed-off head and it has exactly two —
  # the shape the merger verifies at landing, and the whole reason stepping
  # the base onto it drops no branch commit. That parentage is what makes the
  # step safe, so it is what the loop tests: not merely that the commit is a
  # merge, and not `^2` alone.
  while :; do
    nxt=$(git rev-list --first-parent "$base..$head" | tail -1)
    [ -n "$nxt" ] || break
    [ "$(git rev-parse "${nxt}^1")" = "$base" ] || break
    # EXACTLY two parents. The merger refuses anything else as "not the
    # bring-forward shape", and an octopus stepped over here would take every
    # parent past the second out of the package with it — silently, in the one
    # script whose job is that a package does not lie.
    git rev-parse -q --verify "${nxt}^3" >/dev/null && break
    p2=$(git rev-parse -q --verify "${nxt}^2") || break
    git merge-base --is-ancestor "$p2" "$BASE" || break
    # A bring-forward is only safe to consume into `base` when it carries
    # NOTHING of its own — a hand edit means the merge itself is content a
    # round must see, so it stays in range instead (#2407 row 44). A plain
    # (non-`local`) assignment at THIS level (not inside a `||`/subshell
    # context) so a `bf_replay_diff` failure trips `set -e` here rather
    # than reading as "no hand edit found".
    #
    # `require_merge_tree` called bare, in THIS shell, before the subshell
    # `bf_replay_diff` runs in: `_merge_tree_checked` set inside that
    # subshell dies with it, so a call only from inside `bf_replay_diff`
    # re-runs `git --version` on every bring-forward. Setting it here first
    # is what the subshell inherits.
    require_merge_tree
    bf_diff=$(bf_replay_diff "$nxt")
    [ -z "$bf_diff" ] || break
    base=$nxt
    echo "--since $since sits under a bring-forward: bounded on $(git rev-parse --short "$base") instead, to leave out ${base_branch}'s landed work" >&2
  done
else
  base=$(git merge-base "$BASE" "$head")
fi

if [ $# -eq 3 ]; then out=$3
else
  dir="$("$(cd "$(dirname "$0")" && pwd)/aos-workspace.sh" "$pr")"
  out="$dir/review-$(git rev-parse --short "$base")..$(git rev-parse --short "$head").diff"
fi

commits=$(git rev-list --count "${base}..${head}")
if [ -n "$since" ] && [ "$commits" -eq 0 ]; then
  # Nothing moved since that head, so there is no fix to review — and this
  # is checked BEFORE the write, because a refusal that has already
  # truncated the caller's file has done more than refuse.
  echo "nothing moved since $(git rev-parse --short "$base"): no round to run" >&2
  exit 2
fi
if [ -z "$since" ] && [ "$commits" -eq 0 ]; then
  # The plain path's base is the merge-base with the PR's base, so zero
  # commits here means head IS that merge-base: it is already an ancestor
  # of the base, not a PR with nothing to review. Same harm as the --since
  # case above (an empty package reads as "nothing to review" rather than
  # "already landed"), different wording because there is no prior verdict
  # to blame it on.
  echo "$head is already on ${base_branch} ($BASE): no range to review." >&2
  exit 2
fi

# THE RESIDUAL. A bring-forward that did not sit directly on the bound is
# still in range — found here by walking the first-parent chain, the same
# parentage test the stepping loop above uses, so a merge only counts if it
# is the shape the merger actually produces (exactly two parents, second on
# the base). Any hit switches the package to the authored delta.
bring_forwards=()
if [ -n "$since" ]; then
  while IFS= read -r c; do
    [ -n "$c" ] || continue
    git rev-parse -q --verify "${c}^3" >/dev/null && continue   # octopus: not this shape
    p2=$(git rev-parse -q --verify "${c}^2") || continue         # not a merge at all
    git merge-base --is-ancestor "$p2" "$BASE" || continue
    bring_forwards+=("$c")
  done < <(git rev-list --first-parent "${base}..${head}")
fi

if [ "${#bring_forwards[@]}" -gt 0 ]; then
  # Bare, in THIS shell, so the Resolution loop's `$(bf_replay_diff …)`
  # subshells below inherit `_merge_tree_checked` already set — same reason
  # as the stepping loop's own bare call above.
  require_merge_tree
  # EXCLUDE anything already on the base, not "first-parent only": a
  # first-parent-only walk also drops any OTHER merge's own second-parent
  # content — an implementer's own side-branch merge, the shape the
  # `merge_shapes`/`off_main` fixtures model — whenever a bring-forward is
  # anywhere else in range. And excluding only the DETECTED bring-forward's
  # own second parent still misses the base's work when a DIFFERENT merge
  # carries it in — a side branch that had itself merged a newer base,
  # rather than rebasing, under a live claim. `^"$BASE"` catches both:
  # every detected bring-forward's second parent is by definition an
  # ancestor of the same base this script just fetched (that
  # ancestry is the shape test above), so excluding the base itself
  # subsumes every per-merge `^<bf>^2` exclusion — one exclusion, not one
  # per bring-forward.
  excludes=("^$BASE")
  # `mapfile` is bash4+; macOS ships bash 3.2, so read the loop by hand.
  authored=()
  while IFS= read -r c; do
    [ -n "$c" ] && authored+=("$c")
  done < <(git rev-list --no-merges --reverse "${base}..${head}" "${excludes[@]}")
  # A range whose only non-bring-forward content is itself another merge
  # (or nothing at all) leaves this empty — and `"${authored[@]}"` on an
  # empty array is `unbound variable` under bash 3.2 + `set -u`. Guard
  # every expansion so that shape reports zero authored commits instead of
  # dying mid-write.
  #
  # But an empty `authored` has two causes the caller must not read alike.
  # The `${excludes[@]}` above can zero it out for a reason that has
  # nothing to do with the range being empty: every one of this range's own
  # non-merge commits is ALSO already an ancestor of the base — the PR
  # landed, or its work landed through another PR — so excluding
  # `^"$BASE"` excludes them too. Telling that apart from the
  # legitimately-empty case (no non-merge commit ever existed in range,
  # e.g. two merges back to back whose only content is the base's own, brought
  # in exactly where a bring-forward is supposed to bring it) needs a count
  # that excludes each detected bring-forward's OWN second parent — not
  # the base wholesale, which is what may have just swallowed a real
  # landed commit. This narrower exclusion is the one the comment above
  # rejected for the diff itself (it misses the base's content reaching the
  # range through some OTHER, undetected merge) — fine here, because that
  # failure mode only ever UNDERcounts a false "already on <base>", never
  # invents one: any commit it still counts genuinely predates every
  # detected bring-forward's own base content.
  if [ "${#authored[@]}" -eq 0 ]; then
    bf_excludes=()
    for m in "${bring_forwards[@]}"; do
      bf_excludes+=("^${m}^2")
    done
    raw_authored=$(git rev-list --no-merges --count "${base}..${head}" "${bf_excludes[@]}")
    if [ "$raw_authored" -gt 0 ]; then
      echo "already on ${base_branch}: every authored commit in ${base}..${head} is already an ancestor of $BASE" >&2
      exit 2
    fi
  fi
  # `> "$out"` truncates it the instant this block starts, so a failure
  # partway through — `bf_replay_diff` refusing a bad replay, say — leaves a
  # half-written file at the caller's own path instead of refusing cleanly.
  # Write to a sibling temp file and move it into place only once the whole
  # block has succeeded.
  #
  # The write runs in its own subshell with its OWN `set -e`, invoked as a
  # PLAIN statement — never as the left side of `||`/`&&`/an `if` condition.
  # Bash disables errexit for a compound command in THAT position, and the
  # disabling propagates into a subshell there even when the subshell sets
  # `-e` itself: `bash -c 'set -e; ( set -e; false; echo still ) || exit 3;
  # echo continued'` prints both lines and exits 0 — the earlier `(…) > "$tmp"
  # || { rc=$?; …; }` shape had exactly this bug, so a failing git inside
  # kept running and a partial package got moved into place with rc=0.
  # Toggling `-e` off around the plain statement, instead, only stops the
  # OUTER script from dying before `rc=$?` runs; the subshell's own `-e`
  # still governs IT correctly since it is no longer in an exempt position.
  tmp="${out}.tmp.$$"
  trap 'rm -f "$tmp"' EXIT
  set +e
  (
    set -e
    echo "# Review package: PR #${pr} ${base}..${head} (authored delta: ${#bring_forwards[@]} bring-forward merge(s) bounded out)"
    echo
    echo "## Commits"
    if [ "${#authored[@]}" -gt 0 ]; then
      for c in "${authored[@]}"; do
        git log -1 --oneline "$c"
      done
    fi
    echo
    echo "## Files changed"
    if [ "${#authored[@]}" -gt 0 ]; then
      for c in "${authored[@]}"; do
        git diff --stat "${c}^..${c}"
      done
    fi
    echo
    echo "## Diff"
    if [ "${#authored[@]}" -gt 0 ]; then
      for c in "${authored[@]}"; do
        echo "### $(git log -1 --oneline "$c")"
        git diff -U10 "${c}^..${c}"
      done
    fi
    for m in "${bring_forwards[@]}"; do
      echo
      echo "## Resolution: $(git log -1 --oneline "$m")"
      cc=$(bf_replay_diff "$m")
      if [ -n "$cc" ]; then
        echo "$cc"
      else
        echo "the merge $(git rev-parse --short "$m") carries nothing of its own"
      fi
    done
  ) > "$tmp"
  rc=$?
  set -e
  [ "$rc" -eq 0 ] || exit "$rc"
  mv "$tmp" "$out"
else
  tmp="${out}.tmp.$$"
  trap 'rm -f "$tmp"' EXIT
  set +e
  (
    set -e
    echo "# Review package: PR #${pr} ${base}..${head}"
    echo
    echo "## Commits"
    git log --oneline "${base}..${head}"
    echo
    echo "## Files changed"
    git diff --stat "${base}..${head}"
    echo
    echo "## Diff"
    git diff -U10 "${base}..${head}"
  ) > "$tmp"
  rc=$?
  set -e
  [ "$rc" -eq 0 ] || exit "$rc"
  mv "$tmp" "$out"
fi

bytes=$(wc -c < "$out" | tr -d ' ')
# The authored-delta path reports its own count: `$commits` still counts
# the base's landed commits pulled in by the bring-forward, and a reader is told
# how much of THIS package there is, not how big the raw range was.
if [ "${#bring_forwards[@]}" -gt 0 ]; then
  report_commits=${#authored[@]}
else
  report_commits=$commits
fi
echo "wrote ${out}: ${report_commits} commit(s), ${bytes} bytes"
# BOTH callers. `--since` does not always bound — a branch commit below a
# bring-forward that fails the shape test above (an octopus, or a merge
# whose second parent is off the base) leaves the range wide — so gating the
# line on the flag switched it off in the one case it is for.
if [ "$bytes" -ge "$LARGE_PACKAGE" ]; then
  if [ "${#bring_forwards[@]}" -gt 0 ]; then
    hint="bring-forward already bounded out; the size is the branch's own"
  elif [ -n "$since" ]; then
    hint="if the bound did not step (a branch commit below the bring-forward), this is ${base_branch}'s landed work, not the delta"
  else
    hint="if a verdict already cited a head, re-run with --since <that head>"
  fi
  echo "  ${bytes} bytes is more than one round reads closely: ${hint}" >&2
fi
