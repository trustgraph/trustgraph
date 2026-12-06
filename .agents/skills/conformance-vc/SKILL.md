---
name: conformance-vc
description: Cross-implementation verification of the W3C Verifiable Credentials 2.0 that the `trust` CLI signs with eddsa-jcs-2022 (Data Integrity, did:key). trust signs and Digital Bazaar's @digitalbazaar/vc + @digitalbazaar/eddsa-jcs-2022-cryptosuite verifies, then the reverse, plus tamper tests that both must reject. Use when touching credential output, signing, verification, JCS canonicalization, DIDs or contexts; when asked about "interop", "conformance", "does another VC library accept this", "verify in JS", or "eddsa-jcs-2022"; or when L5 of rust-verify is red. Ships tests/js/conformance.mjs as an UNRUN TEMPLATE that needs a compatibility spike first.
---

# conformance-vc

trust's own tests prove that its signer and verifier agree **with each
other**. This proves they agree **with the standard**, using a verifier the
builder doesn't control and can't stub. It is L5 in `rust-verify`.

> **Status: template, not run.** [templates/conformance.mjs](templates/conformance.mjs)
> follows Digital Bazaar's documented APIs but hasn't been run against
> `trust`. Do the spike in [references/spike.md](references/spike.md) first,
> and say "template, not run" in any PR that cites it until then.

## What the test checks

1. **Setup:** trust has a key and verifies its own credentials, across 5
   atom shapes (negative, `4/5` scaled, tags, unicode extras, nine-digit
   value, DID target, no timestamp).
2. **Rust → JS:** each trust-signed credential passes `vc.verifyCredential`
   with `DataIntegrityProof` + `eddsa-jcs-2022`.
3. **JS → Rust:** `trust convert --to credential` builds the unsigned
   credential, JS signs it with a fresh `did:key`, and `trust verify` accepts
   it and returns the same atom.
4. **Tampering, both directions:** 13 tampers (subject value, id, content,
   extra, `validFrom`, issuer swap, verification method swap, both swapped,
   one proofValue character, `created`, cryptosuite, proofPurpose, dropped
   context). **Both** implementations must reject each one, and the
   untampered baseline must verify first, so a test can't pass vacuously.

## Adopt it (after the spike)

```sh
cp <this skill>/templates/conformance.mjs tests/js/conformance.mjs   # new test file: allowed
# devDependencies (human review, label needs-human-dep-review), exact versions pinned in pnpm-lock.yaml:
#   @digitalbazaar/vc @digitalbazaar/data-integrity @digitalbazaar/eddsa-jcs-2022-cryptosuite
#   @digitalbazaar/ed25519-multikey @digitalbazaar/did-method-key
pnpm install
cargo build -p trustgraph-cli --locked
node tests/js/conformance.mjs target/debug/trust
```

- It runs offline. The document loader serves the bundled VC contexts, a
  **stub** for `https://trustgraph.net/ns/v1` (not published yet; roadmap
  phase 1), and resolves `did:key` locally.
- CI wiring goes in `.github/workflows/ci.yml`, which is frozen: propose the
  step in the PR and a human adds it.
- trust's README promise this checks: signed atoms "are standard W3C
  Verifiable Credentials 2.0 using the eddsa-jcs-2022 cryptosuite, so any VC
  library can verify them". The roadmap's phase 1 acceptance test is
  "Digital Bazaar's @digitalbazaar/vc with the eddsa-jcs-2022 suite verifies
  a credential signed by trust".

## When it fails

| Failure | First suspect | Do |
|---|---|---|
| JS rejects every trust credential | Harness: context loading, exports, versions | Fix the harness (`documentLoader`, imports). Spike questions 2–4 |
| JS rejects some atom shapes only | JCS edge (unicode, number formatting, empty or absent fields) | Minimize to one credential; compare canonical bytes (`trust convert --to canonical`) with a JS JCS. A trust bug in signing is **human-only** |
| trust rejects JS credentials | Proof `@context`, `created` format, extra fields from `vc.issue` | Compare field by field with trust's output (spike question 5) |
| One side accepts a tamper | A real verification hole | **Stop.** Security bug: report to a human with the tamper name and credential. Don't patch `verify` yourself |

## Never

- Edit `crates/trustgraph-core/src/{credential,keys,canonical,id}.rs` to make
  this pass. Signing and verification are human-only (factory threat model).
- Remove a tamper, relax an assertion, add `test.skip`, or catch and ignore a
  library error (the guard blocks skips, and this is an oracle file once merged).
- Fetch contexts from the network at test time, or unpin library versions.

## Later

- A second independent verifier: SUNET Go `vc20/crypto/jcs` in a container.
- Differential fuzzing of JCS (bolero over generated JSON, trust vs. a JS JCS).
- Vendored W3C vectors under `tests/vectors/` with `SHA256SUMS` (frozen paths).
