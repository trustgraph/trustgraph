#!/usr/bin/env bash
# End-to-end test of scripts/autonomy-score.py with real keys and signed Trust
# Atoms in a scratch TRUST_HOME. Skips (exit 0) when Trust Graph's `trust` CLI
# is unavailable. Set TRUST_BIN to point at it if `trust` on PATH is another
# tool (p11-kit ships one).
set -euo pipefail
cd "$(dirname "$0")/../.."

TRUST=${TRUST_BIN:-$(command -v trust || true)}
if [ -z "$TRUST" ] || ! "$TRUST" --version 2>/dev/null | grep -q '^trust [0-9]'; then
  echo "skip: test_autonomy_score.sh needs Trust Graph's trust CLI (set TRUST_BIN, or: cargo install --locked --git https://github.com/trustgraph/trustgraph-rust-cli trustgraph-cli)"
  exit 0
fi
export TRUST_BIN=$TRUST

work=$(mktemp -d "${TMPDIR:-/tmp}/test-autonomy.XXXXXX")
trap 'rm -rf "$work"' EXIT
export TRUST_HOME=$work/keys   # every signer's key lives here, named
ratings=$work/ratings
mkdir -p "$ratings"

pass=0 fail=0
ok()  { echo "ok   - $1"; pass=$((pass + 1)); }
bad() { echo "FAIL - $1"; fail=$((fail + 1)); }

did_of() { "$TRUST" key show "$1" | python3 -c 'import json,sys; print(json.load(sys.stdin)["did"])'; }
for k in factory owner m2 outsider sock; do "$TRUST" key new "$k" >/dev/null; done
FACTORY=$(did_of factory) OWNER=$(did_of owner) M2=$(did_of m2) SOCK=$(did_of sock)

# rate KEY CLASS COUNT VALUE [LAST_VALUE]: COUNT signed ratings of the factory,
# one second apart; the last one gets LAST_VALUE (default VALUE).
seq_no=0
rate() {
  local key=$1 cls=$2 n=$3 v=$4 last=${5:-$4} i val
  for ((i = 1; i <= n; i++)); do
    seq_no=$((seq_no + 1)); val=$v; [ "$i" -eq "$n" ] && val=$last
    "$TRUST" atom --key "$key" --target "$FACTORY" --content "factory:$cls" --value "$val" \
      --extra "pr=https://github.com/o/r/pull/$seq_no" \
      --timestamp "$(printf '2026-11-01T%02d:%02d:%02dZ' $((seq_no / 3600)) $((seq_no / 60 % 60)) $((seq_no % 60)))" \
      --sign
  done >> "$ratings/$key.ndjson"
}

# The owner trusts m2 about tests; m2's ratings count through the lens.
"$TRUST" atom --key owner --target "$M2" --content factory:tests --value 1 --sign > "$ratings/delegation.json"

rate owner tests 8 0.6 0.9        # owner: 8 ratings, latest 0.9
rate m2 tests 4 0.9               # m2: 4 more -> 12 trusted ratings
rate owner docs 5 1               # high score, too few ratings -> rung 0
rate owner feature 24 0.8 0.9     # 24 ratings, latest 0.9 -> rung 2
rate owner format 25 1 0.5        # many ratings, latest 0.5 -> demoted to 0
rate owner crypto 30 1            # perfect, but a `never` class
rate outsider docs 20 1           # not trusted by owner: no effect, not counted

# Gaming attempts that must not count:
# the factory boosts itself via a sock puppet the owner never trusted...
"$TRUST" atom --key factory --target "$SOCK" --content factory:tests --value 1 --sign > "$ratings/sock1.json"
rate sock tests 20 1
# ...and a tampered rating.
python3 - "$ratings/owner.ndjson" > "$ratings/tampered.json" <<'PY'
import json, sys
d = json.loads(open(sys.argv[1]).readline()); d["credentialSubject"]["value"] = "-1"; print(json.dumps(d))
PY

run() { python3 scripts/autonomy-score.py --ratings "$ratings" --factory "$FACTORY" --maintainer "$OWNER" "$@"; }
out=$(run --json 2>"$work/stderr")
cat "$work/stderr"

check() { # class field expected
  local got
  got=$(python3 -c 'import json,sys
for l in sys.stdin:
    r=json.loads(l)
    if r["class"]==sys.argv[1]: print(r[sys.argv[2]])' "$1" "$2" <<<"$out")
  if [ "$got" = "$3" ]; then ok "$1 $2 = $3"; else bad "$1 $2: expected $3, got '$got'"; fi
}
check tests score 0.9
check tests ratings 12
check tests rung 1
check docs ratings 5
check docs rung 0
check feature rung 2
check format score 0.5
check format rung 0
check crypto rung never

expect() { # description, command...
  local what=$1; shift
  if "$@"; then ok "$what"; else bad "$what"; fi
}
expect "tampered credential rejected" grep -q '1 invalid' "$work/stderr"
expect "factory-issued atom skipped" grep -q '1 self-issued' "$work/stderr"

# Demotion: one newer low rating from the owner drops tests to rung 0.
seq_no=999; rate owner tests 1 0.3
out=$(run --json --class tests 2>/dev/null)
check tests score 0.3
check tests rung 0

# Human-readable table renders.
table=$(run --class tests --class crypto 2>/dev/null)
expect "table output" grep -q '^crypto .*never' <<<"$table"

echo "autonomy-score: $pass passed, $fail failed"
[ "$fail" -eq 0 ]
