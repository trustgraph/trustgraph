#!/usr/bin/env bash
# Tests for scripts/provenance.py: build a statement from a fixture PR, turn
# it into a Trust Atom, and (when Trust Graph's `trust` CLI is available) sign
# and verify it the way .github/workflows/provenance.yml does. Also checks the
# committed example credential still verifies.
set -euo pipefail
cd "$(dirname "$0")/../.."

work=$(mktemp -d "${TMPDIR:-/tmp}/test-provenance.XXXXXX")
trap 'rm -rf "$work"' EXIT
pass=0 fail=0
ok()  { echo "ok   - $1"; pass=$((pass + 1)); }
bad() { echo "FAIL - $1"; fail=$((fail + 1)); }
expect() { local what=$1; shift; if "$@" >/dev/null; then ok "$what"; else bad "$what"; fi; }
expect_fail() { local what=$1; shift; if "$@" >/dev/null 2>&1; then bad "$what"; else ok "$what"; fi; }

P=scripts/provenance.py
FIX=scripts/test/fixtures/factory-pr.json
DID=did:key:z6MknYhUp4t7UMJfMTuM5zcBodM5pSoGpTuovz7CGRJbugW1
REF=0000000000000000000000000000000000000001
REPO=trustgraph/trustgraph-rust-cli

statement() { python3 "$P" statement --pr-json "$1" --repo "$REPO" --factory-ref "$REF" --factory-did "$DID" "${@:2}"; }

statement "$FIX" --signer-run-url https://github.com/$REPO/actions/runs/9 > "$work/statement.json"
field() { python3 -c 'import json,sys
d=json.load(open(sys.argv[1]))
for k in sys.argv[2].split("."): d=d[int(k)] if isinstance(d,list) else d[k]
print(json.dumps(d) if not isinstance(d,str) else d)' "$work/statement.json" "$1"; }
eq() { local got; got=$(field "$1"); if [ "$got" = "$2" ]; then ok "$1 = $2"; else bad "$1: expected $2, got $got"; fi; }

eq _type https://in-toto.io/Statement/v1
eq subject.0.digest.gitCommit 0123456789abcdef0123456789abcdef01234567
eq predicate.factory.ref "$REF"
eq predicate.taskClass tests
eq predicate.issues '["https://github.com/trustgraph/trustgraph-rust-cli/issues/41"]'
eq predicate.review.mergedBy maintainer-a
eq predicate.review.approvedBy '["maintainer-a"]'
eq predicate.checks.passed.0.name oracle-diff
eq predicate.checks.passed.1.name "Test (ubuntu-latest)"
eq predicate.checks.notPassed.0.name Mutants
eq predicate.agentClaims.model claude-opus-5-5
eq predicate.agentClaims.factoryVersion 0.2.0
eq predicate.agentClaims.runUrlInThisRepo true

# Refusals: not merged, from a fork, missing label, bad DID.
mutate() { python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); exec(sys.argv[2]); print(json.dumps(d))' "$FIX" "$1" > "$work/m.json"; }
refuses() { if statement "$work/m.json" >/dev/null 2>&1; then bad "refuses $1"; else ok "refuses $1"; fi; }
mutate 'd["state"]="CLOSED"'; refuses "unmerged PR"
mutate 'd["isCrossRepository"]=True'; refuses "fork PR"
mutate 'd["labels"]=[]'; refuses "PR without ai-generated"
expect_fail "refuses a non-did:key" python3 "$P" statement --pr-json "$FIX" --repo r/r --factory-ref x --factory-did did:web:x

# Atom: strings only in extra, statement embedded with its sha256.
python3 "$P" atom --statement "$work/statement.json" --factory-did "$DID" --timestamp 2026-12-01T12:00:00Z > "$work/atom.json"
expect "atom embeds the statement and its sha256" python3 - "$work/atom.json" "$work/statement.json" <<'PY'
import hashlib, json, sys
a = json.load(open(sys.argv[1])); st = json.load(open(sys.argv[2]))
x = a["extra"]
assert a["target"] == st["predicate"]["pullRequest"]["url"] and a["content"] == "factory:pr" and a["value"] == "1"
assert all(isinstance(v, str) for v in x.values())
assert json.loads(x["provenance"]) == st
assert hashlib.sha256(x["provenance"].encode()).hexdigest() == x["provenanceSha256"]
assert x["taskClass"] == "tests"
PY
expect_fail "atom refuses a statement for another DID" python3 "$P" atom --statement "$work/statement.json" --factory-did did:key:z6MkOther

# Comment: the title's ``` cannot break out of the fenced block.
printf '{"valid":true,"id":"QmX","issuer":"%s"}\n' "$DID" > "$work/verify.json"
cp docs/examples/agent-run-credential.json "$work/credential.json"
python3 "$P" comment --statement "$work/statement.json" --credential "$work/credential.json" --verify "$work/verify.json" > "$work/comment.md"
expect "comment uses a fence longer than any backtick run" grep -q '^````json$' "$work/comment.md"
expect_fail "comment does not @-mention the merger" grep -q "@maintainer" "$work/comment.md"

# Signing round trip, if the trust CLI is here.
TRUST=${TRUST_BIN:-$(command -v trust || true)}
if [ -n "$TRUST" ] && "$TRUST" --version 2>/dev/null | grep -q '^trust [0-9]'; then
  export TRUST_HOME=$work/home
  "$TRUST" key new factory >/dev/null
  key=$("$TRUST" key export factory 2>/dev/null)
  printf '%s' "$key" | TRUST_HOME=$work/ci "$TRUST" key import factory >/dev/null
  did=$("$TRUST" key show factory | python3 -c 'import json,sys; print(json.load(sys.stdin)["did"])')
  statement "$FIX" > "$work/s2.json"
  python3 - "$work/s2.json" "$did" <<'PY'
import json, sys
st = json.load(open(sys.argv[1])); st["predicate"]["factory"]["did"] = sys.argv[2]
json.dump(st, open(sys.argv[1], "w"))
PY
  python3 "$P" atom --statement "$work/s2.json" --factory-did "$did" > "$work/a2.json"
  TRUST_HOME=$work/ci "$TRUST" sign --key factory "$work/a2.json" > "$work/c2.json"
  expect "signed credential verifies with no key present" env TRUST_HOME="$work/empty" "$TRUST" verify "$work/c2.json"
  python3 - "$work/c2.json" > "$work/c2-tampered.json" <<'PY'
import json, sys
c = json.load(open(sys.argv[1])); x = c["credentialSubject"]["extra"]
st = json.loads(x["provenance"]); st["predicate"]["review"]["mergedBy"] = "mallory"
x["provenance"] = json.dumps(st, sort_keys=True, separators=(",", ":")); print(json.dumps(c))
PY
  expect_fail "editing the embedded statement breaks the signature" env TRUST_HOME="$work/empty" "$TRUST" verify "$work/c2-tampered.json"
  expect "committed example credential still verifies" env TRUST_HOME="$work/empty" "$TRUST" verify docs/examples/agent-run-credential.json
else
  echo "skip: signing round trip needs Trust Graph's trust CLI (set TRUST_BIN)"
fi

echo "provenance: $pass passed, $fail failed"
[ "$fail" -eq 0 ]
