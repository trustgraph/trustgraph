#!/usr/bin/env bash
# What will this PR close on merge? Both channels, in one read.
#
#   usage: check-closing-intent.sh <pr-number> [--expect "N N N"]
#
#   exit 0  the channels agree, and nothing denies a link it is making
#   exit 1  FAIL — a row below says which
#   exit 2  usage, or a read failed
#
# THERE ARE TWO CHANNELS AND `closingIssuesReferences` READS ONE. It reports
# the PR BODY. GitHub also auto-closes from the commit messages landing on the
# default branch, and this repo merges with a merge commit, so every commit
# message on the branch lands there. A body reading `Refs #N` over a commit
# trailer reading `Closes #N` retires `#N` on merge having passed every
# documented read — measured on #747 (2026-08-19): four parties checked the
# forge, all four correctly got `[740]`, and #710 closed two seconds after the
# merge, attributed to commit `30675624` (#753).
#
# The close is irreversible in the way that matters: nobody re-reads a closed
# issue. Three roles ran this check by hand — the implementer before opening,
# the worker verifying its subagent, the merger before landing — and it is
# mechanical in all three, which is why it is one script.
set -uo pipefail

die() { echo "check-closing-intent: $*" >&2; exit 2; }

PR=""; EXPECT=""; EXPECT_SET=0
while [ $# -gt 0 ]; do
  case "$1" in
    # `--expect ""` is a real assertion — "this closes NOTHING" — and is not
    # the same as omitting the flag. Guarding on emptiness made the two
    # identical, so a caller stating that intent was silently ignored: an
    # exact check failing quietly, which is the class this script exists for.
    --expect) EXPECT="${2-}"; EXPECT_SET=1; shift 2 ;;
    -h|--help) sed -n '2,10p' "$0"; exit 0 ;;
    -*) die "unknown flag: $1" ;;
    *) PR="$1"; shift ;;
  esac
done
[ -n "$PR" ] || die "usage: check-closing-intent.sh <pr-number> [--expect \"N N N\"]"
command -v gh >/dev/null || die "gh not on PATH"

# THE SEPARATOR IS A SPACE OR A COLON, BECAUSE THAT IS WHAT IS MEASURED.
#
# An earlier form of this widened it to any punctuation, on the belief that a
# conventional-commit subject `fix(#N):` closes #N. IT DOES NOT. Measured
# three ways: #986 is OPEN with `closedAt: null` and ZERO `closed` timeline
# events though `fix(#986):` landed on main as one commit, 2f46e224 — the
# other `(#986)` subjects there are `refactor(` and `docs(`, carry no closing
# keyword at all, and are evidence of nothing; #975 took five
# `fix(#975):` commits and its one `closed` event has `commit_id: null` from a
# human 2h33m later; and the positive control `Closes #710` DID close, with
# commit_id attribution, through the same delivery path.
#
# Replayed over the 60 most recently merged PRs, the wide pattern produced
# TWO false MISMATCHes the narrow one does not, and zero true ones.
#
# The belief entered from a merger note that said in terms "I could not settle
# it — confirm it inert or correct the message before landing". It was never
# settled, and shipping an unsettled parser belief into an exit code that
# three roles act on sends a merger to hold a clean PR and an author to
# rewrite a correct message. Raised on #1079.
#
# The leading `\b` stays, and is measured in the other direction: without it
# `prefix#129` and `affixes #130` match.
#
# `fix: #N` IS MEASURED, AND IT CLOSES — which is why the colon is in the
# pattern. Measured on PR #1250's own body, both directions, nothing else
# changed between the reads: with `fixed: #1227` present,
# `closingIssuesReferences` listed `1227 1248`; with only that line removed,
# `1248`. The shipped space-only pattern scored that line 0. Raised on #1180,
# which measured the same shape on #1162 first.
#
# The colon is optional and it does not reach the parenthesis form: `fix(#N):`
# has a `(` where the pattern wants `:` or a space, so the measurement above
# it stands untouched.
#
# MEASURED SINCE, and two of the three DO match. `closes#N`: the separator is
# `:? *`, zero or more spaces, so it needs none. `bug-fix #N`: `-` is itself a
# word boundary, so the leading `\b` admits it while still rejecting the
# `affixes #130` the line above justifies that `\b` with. Both are over-matches
# and the note below governs them, counted into EXTRA -> MISMATCH and into
# `--expect` like every other hit.
#
# STILL UNMEASURED, deliberately not claimed either way: `closes owner/repo#N`,
# which this pattern does not match. If it turns out to close, that is a false
# NEGATIVE and the #747 hazard is back — so it wants measuring, not assuming,
# in either direction. The other two sat in this list claimed unmatched for as
# long as the list existed; raised on #1205.
#
# OVER-MATCHING IS NOT HARMLESS HERE, whatever an earlier comment said. That
# was true of the grep this replaces, where a human read every hit. Every hit
# here is counted into EXTRA -> MISMATCH, into WILL_CLOSE -> `closes`, and
# into --expect.
#
# IT MATCHES INSIDE QUOTES, BACKTICKS AND NARRATION IN A COMMIT MESSAGE, and
# what that is grounded in matters. In a BODY the forge is measured NOT to
# parse a code span (#941, #900), and the body scan excludes them. On the
# COMMIT side nothing here has measured the forge either way: what was
# observed on #1049 is THIS SCRIPT's channel counting a backticked keyword,
# not GitHub acting on one — #1002's only `closed` event carries
# `commit_id: null` and a human actor, so the forge did nothing.
#
# So this is a deliberate ASYMMETRY on an unmeasured question, not a measured
# behavior: a false MISMATCH costs one row a human reads, a false negative
# costs #747.
KEYS='\b(close[sd]?|fix(e[sd])?|resolve[sd]?):? *#[0-9]+'

nums() { grep -oiE "$KEYS" | grep -oE '[0-9]+' | sort -un; }
# REJECT, NEVER DISCARD. This dropped any token carrying a `#`, so
# `--expect "#993"` compared an EMPTY want against the real closing set — and
# on a PR that closes nothing, both sides were empty and it printed OK at exit
# 0. Every issue reference in the skills' prose carries a `#`, so that is the
# spelling a reader reaches for. An exact check that silently discards its own input is the
# failure this script exists to catch, one layer in. Raised on #1079.
setof() { printf '%s' "${1:-}" | tr ' ' '\n' | grep -E '^[0-9]+$' | sort -un; }

# VALIDATED IN THE MAIN SHELL, not inside setof. A `die` inside a command
# substitution kills the SUBSHELL and the script carries on — so the check
# appeared to work (it exited 1) while the reason was an empty want compared
# against a non-empty closing set. On a PR that closes nothing both sides are
# empty, they compare equal, and it prints OK at exit 0: the original defect,
# still there behind a fix that looked like it held.
expect_is_bare_numbers() {
  local t
  for t in $1; do
    case "$t" in ""|*[!0-9]*) return 1 ;; esac
  done
  return 0
}

if [ "$EXPECT_SET" = 1 ] && ! expect_is_bare_numbers "$EXPECT"; then
  die "--expect takes bare issue numbers separated by spaces, got: $EXPECT"
fi

BODY="$(gh pr view "$PR" --json body --jq .body 2>/dev/null)" \
  || die "cannot read PR $PR's body"
REFS="$(gh pr view "$PR" --json headRefName,baseRefName \
         --jq '"\(.headRefName)\t\(.baseRefName)"' 2>/dev/null)" \
  || die "cannot read PR $PR's refs"
BRANCH="${REFS%%$'\t'*}"; BASE="${REFS##*$'\t'}"

# THE FORGE CHANNEL EXISTS ONLY ON A PR INTO THE DEFAULT BRANCH. GitHub fills
# `closingIssuesReferences` only then; a fleet base like `next` reads `[]`
# whatever the body says, so judging it there FAILed every fleet PR (#129,
# seen on #120 and #127). Read the default from the repo, never from
# AOS_BASE_BRANCH (that is the fleet base, the very thing that differs), and
# the same way #120 reads it for pr-merge-land.sh. An empty or failed read
# stops: guessing `main` would pass or fail a PR on a guess.
DEFAULT_BRANCH="$(gh repo view --json defaultBranchRef \
                   --jq .defaultBranchRef.name 2>/dev/null)" \
  || die "cannot read the repo's default branch"
[ -n "$DEFAULT_BRANCH" ] || die "cannot read the repo's default branch (empty)"
FORGE_APPLIES=1
[ "$BASE" = "$DEFAULT_BRANCH" ] || FORGE_APPLIES=0

# closingIssuesReferences reads EMPTY for ~a minute right after `gh pr
# create`, even with a correct `Closes #N` in the body (#1225, measured on
# PR #1222) — a body edit that changes nothing populates it immediately,
# which is the tell that this is a lag, not a real absence. Retried ONLY
# while the read comes back empty, and said OUT LOUD in the output every
# time: a retried pass read as a first-pass pass is the exact failure mode
# #1225 was filed over. A non-empty read is never retried — this cannot
# distinguish a real "closes nothing" PR from the stale window, so it pays
# the wait on every closes-nothing PR too rather than risk the false MISMATCH.
# Off the default branch there is no forge channel to read, so no read and
# no retry; into the default branch the retry runs exactly as before.
CLOSING_RETRY_SLEEP="${CHECK_CLOSING_RETRY_SLEEP:-2}"
CLOSING_RETRY_TRIES=3
read_forge() {
  gh pr view "$PR" --json closingIssuesReferences \
    --jq '[.closingIssuesReferences[].number] | sort | .[]' 2>/dev/null
}
FORGE=""
if [ "$FORGE_APPLIES" = 1 ]; then
  FORGE="$(read_forge)" || die "cannot read PR $PR"
  forge_tries=0
  while [ -z "$FORGE" ] && [ "$forge_tries" -lt "$CLOSING_RETRY_TRIES" ]; do
    forge_tries=$((forge_tries + 1))
    echo "RETRY     closingIssuesReferences empty, retrying ($forge_tries/$CLOSING_RETRY_TRIES) — it lags a PR create (#1225)"
    sleep "$CLOSING_RETRY_SLEEP"
    FORGE="$(read_forge)" || die "cannot read PR $PR"
  done
fi

# The commit channel is read from the REMOTE branch, not a local checkout: the
# merge lands what origin has, and a local ref is routinely a stale copy or
# carries an unpushed commit. `git fetch` first for the same reason.
git rev-parse --git-dir >/dev/null 2>&1 || die "not in a git repo"
git fetch -q --no-auto-maintenance origin "$BASE" "$BRANCH" 2>/dev/null \
  || die "could not fetch origin $BASE $BRANCH"
COMMIT_TEXT="$(git log "origin/${BASE}..origin/${BRANCH}" --format='%B' 2>/dev/null)" \
  || die "could not read commits on origin/$BRANCH"

# A REFERENCE INSIDE A CODE SPAN DOES NOT CLOSE, IN A BODY, and that much is
# measured rather than assumed — the commit side is unmeasured and the
# asymmetry above says so.
#
# PR #941's body carries `Closes #905` and `Closes #861` inside
# backticks and its closingIssuesReferences is `[935]` — neither. PR #900
# carries `Closes #899` the same way and closes `[752,775,868,898]`. Both are
# bodies DENYING a link in the good way: "deliberately not carrying
# `Closes #905`". Scanned raw, they are the two lines that survived the
# scoped-negation fix over the 80 most recently merged PRs — and both are
# FALSE, because the reader who wrote them was right.
#
# So the body is scanned with inline code spans removed. #1045's real case
# carries no backticks and is still caught.
BODY_PROSE="$(printf '%s\n' "$BODY" | sed 's/`[^`]*`//g')"
BODY_NUMS="$(printf '%s\n' "$BODY_PROSE" | nums)"
COMMIT_NUMS="$(printf '%s\n' "$COMMIT_TEXT" | nums)"
FORGE_NUMS="$(setof "$(printf '%s' "$FORGE" | tr '\n' ' ')")"
# What the PR DECLARES it closes: the forge's parse into the default branch;
# off it, the body's own parse (code spans removed), which is what the forge
# would read once the work reaches the default branch.
if [ "$FORGE_APPLIES" = 1 ]; then DECLARED="$FORGE_NUMS"; else DECLARED="$BODY_NUMS"; fi

# `printf '%s' ""` emits NO LINE, so a `sed 's/^$/none/'` on it has nothing
# to match and prints nothing — an empty row reading as a value rather than as
# "none". Shell default expansion is the spelling that works on an empty set.
row() { local v; v="$(echo $1)"; printf '%s' "${v:-$2}"; }

FAIL=0
echo "CLOSING INTENT #${PR}  (${BRANCH} -> ${BASE})"
if [ "$FORGE_APPLIES" = 1 ]; then
  echo "  forge     $(row "$FORGE_NUMS" 'no closing reference')"
else
  echo "  forge     n/a — base ${BASE} is not the default branch ${DEFAULT_BRANCH}; GitHub links closing issues only into it, so the body stands in"
fi
echo "  body      $(row "$BODY_NUMS" 'no closing keyword')"
echo "  commits   $(row "$COMMIT_NUMS" 'no closing keyword')"

# Every matching body line is PRINTED, not counted. This is where a negation
# hides, and a reader who sees the sentence recognizes it instantly while no
# summary line ever would.
if [ -n "$BODY_NUMS" ]; then
  echo "  body lines"
  printf '%s\n' "$BODY_PROSE" | grep -inE "$KEYS" | sed 's/^/    /'
fi

# A NEGATED HIT IS STILL A HIT. GitHub does not parse negation: a sentence
# written to PREVENT the link IS the link. Measured on #1045 — a body whose
# only other reference to a track was a `Refs` opened with that track in its
# closing set, because it also carried a disclaimer of the form "nothing here
# closes #NNN — items remain on the track".
#
# THE NEGATION MUST SCOPE OVER THE REFERENCE — never test the whole line
# for a negation WORD. Measured over the 40 most recently
# merged PRs in this repo, that bag-of-words test fired on FOUR of them, all
# ordinary: `Closes #NNN. … no behavior change.` is the commonest shape here,
# and one of the four was a body correctly EXPLAINING its own closing intent.
# A check that fires on 10% of ordinary bodies is routed around inside a week,
# and what is lost is the protection it exists for. It also missed every
# denial anyone actually writes — `doesn't close`, `won't close`, `Cannot
# close` — because `\bn't\b` cannot match inside `doesn't`: there is no word
# boundary between `s` and `n`. That alternative was dead text, and no test
# exercised it. Both halves of that were found in review on #1079.
#
# The pattern requires the negation BEFORE the keyword with NO CLAUSE
# BOUNDARY between them, and within 40 characters. Same sweep: 0 of 40, and
# all five denial forms caught.
#
# BOTH BOUNDS ARE LOAD-BEARING and neither was pinned at first: replacing
# `[^,;.!?]{0,40}` with `.*` left every test green, because all three
# real-body controls are clean for OTHER reasons — a negation AFTER the
# keyword, or a reference inside a code span — so none of them decided it.
# Two fixtures now do: a negation in a PRECEDING clause, and one far enough
# ahead in the same clause that only a wider distance would reach it.
NEG="(\b(no|not|nothing|none|never|neither|without|cannot)\b|n't)[^,;.!?]{0,40}"
DENIALS="$(printf '%s\n' "$BODY_PROSE" | grep -inE "${NEG}${KEYS}" || true)"
if [ -n "$DENIALS" ]; then
  echo "  NOTE      a line DENIES a link it makes; GitHub ignores negation, so these close anyway:"
  printf '%s\n' "$DENIALS" | sed 's/^/    /'
  echo "            (heuristic, does not fail; use --expect for an exact check)"
fi

# The #747 shape: a commit trailer closing what the body never declared.
#
# NOT `comm`. Both lists are sorted NUMERICALLY, and `comm` compares STRINGS —
# the two orders agree only while every number has the same width. `1043`
# sorts BEFORE `951` lexically and after it numerically, so `comm` over these
# lists returns garbage the moment a repo passes its 1000th issue. Measured on
# the real PR #1064: every number was declared in the body and the MISMATCH
# row fired anyway. A set difference that does not care about order is the
# right tool; with an empty pattern file `grep -vxF -f` matches nothing and
# `-v` therefore returns everything, which is the correct answer when the
# body declares nothing at all.
EXTRA="$(printf '%s\n' $COMMIT_NUMS \
         | grep -vxF -f <(printf '%s\n' $DECLARED) 2>/dev/null || true)"
if [ -n "$(echo $EXTRA)" ]; then
  echo "  MISMATCH  commit messages close $(echo $EXTRA), not declared in the body; they close on merge."
  echo "            Fix the COMMIT MESSAGE before the PR opens; after that the merger holds it."
  FAIL=1
fi

WILL_CLOSE="$(printf '%s\n%s\n' "$DECLARED" "$COMMIT_NUMS" | grep -E '^[0-9]+$' | sort -un)"
echo "  closes    $(row "$WILL_CLOSE" nothing)"

if [ "$EXPECT_SET" = 1 ]; then
  WANT="$(setof "$EXPECT")"
  if [ "$(echo $WANT)" != "$(echo $WILL_CLOSE)" ]; then
    echo "  EXPECTED  $(echo $WANT), got $(echo $WILL_CLOSE)"
    FAIL=1
  fi
fi

if [ "$FAIL" = 0 ]; then
  echo "RESULT: OK — both channels agree; closes $(row "$WILL_CLOSE" nothing)"
  exit 0
fi
echo "RESULT: FAIL — read the rows above before merge"
exit 1
