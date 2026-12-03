# Spike: confirm Digital Bazaar interoperates with trust's credentials

`templates/conformance.mjs` is written from the libraries' documented
patterns and has **not been run**. Before adopting it, a human (or a factory
run on an issue labelled `spike`) answers these questions and records the
answers in the PR that adds the test.

## What trust emits (checked against `6c824a0`)

```json
{"@context":["https://www.w3.org/ns/credentials/v2","https://trustgraph.net/ns/v1"],
 "type":["VerifiableCredential","TrustAtomCredential"],
 "issuer":"did:key:z6Mk…","validFrom":"2026-01-01T00:00:00Z",
 "credentialSubject":{"id":"https://sushi.example","content":"sushi","value":"0.9","extra":{"lang":"en"}},
 "proof":{"type":"DataIntegrityProof","cryptosuite":"eddsa-jcs-2022","created":"…",
          "verificationMethod":"did:key:z6Mk…#z6Mk…","proofPurpose":"assertionMethod",
          "@context":["https://www.w3.org/ns/credentials/v2","https://trustgraph.net/ns/v1"],
          "proofValue":"z…"}}
```

- `value` is a **string** (exact decimal). `validFrom` is absent with `--no-timestamp`.
- trust's `verify` requires: proof type and cryptosuite as above,
  `proofPurpose = assertionMethod`, the proof's `@context` a prefix of the
  document's, and the `verificationMethod` DID equal to `issuer`. It passes the
  W3C `eddsa-jcs-2022` vectors (`credential.rs` tests).

## Questions

1. **Packages and versions.** Do these resolve and work together on Node 24?
   `@digitalbazaar/vc`, `@digitalbazaar/data-integrity`,
   `@digitalbazaar/eddsa-jcs-2022-cryptosuite` (npm showed 1.0.0, last
   published 2025-02, as of 2026-12), `@digitalbazaar/ed25519-multikey`,
   `@digitalbazaar/did-method-key`. Record the exact versions; they go in the
   lockfile, which is an oracle path.
2. **Exports.** Is the suite exported as `cryptosuite` from
   `@digitalbazaar/eddsa-jcs-2022-cryptosuite`? Is there `vc.defaultDocumentLoader`?
   Does `didMethodKey.driver().use({multibaseMultikeyHeader: "z6Mk", fromMultibase})`
   resolve both `did:key:…` and `did:key:…#…`?
3. **The unpublished context.** `https://trustgraph.net/ns/v1` doesn't exist
   yet. Does the VC library need to dereference it (JSON-LD safe mode,
   protected-term checks) even though JCS signing doesn't? Does the stub in
   the template satisfy it? Does it conflict with the protected VC v2 terms?
   The stub must be replaced by the real context once phase 1 publishes it.
4. **VC 2.0 shape.** Does `vc.verifyCredential` accept a v2 credential with
   `validFrom` but no `id`, and with `validFrom` absent? Does `vc.issue` add
   or require fields (`id`, `validFrom`, `issuanceDate`) that change what trust
   then sees?
5. **Proof `@context`.** The eddsa-jcs-2022 spec copies the document's
   `@context` into the proof. Does Digital Bazaar emit it exactly as trust
   expects (same array, as a prefix)? Does it accept trust's?
6. **Issuer binding.** Does `vc.verifyCredential` reject a credential whose
   `issuer` isn't the verification method's controller (the "issuer swapped"
   tamper)? trust does.
7. **Number vs string.** If JS signs a credential whose `value` is a JSON
   number, trust's JCS sees the same bytes, but trust's atom parser will
   normalize it. Record what happens. trust itself always emits strings.

## Outcomes

- **All green:** adopt the template as `tests/js/conformance.mjs`, add the deps
  (label `needs-human-dep-review`), and have a human add a CI step to
  `.github/workflows/ci.yml` (frozen), for example in the `node` job:
  `cargo build -p trustgraph-cli --locked && node tests/js/conformance.mjs target/debug/trust`.
- **JS rejects trust's output:** don't touch signing code (human-only).
  Write up the exact error and a minimal credential, and decide with a human
  whether it's a trust bug, a context-loading issue, or a library limitation.
- **Library limitation:** try an independent verifier instead, such as Go's
  SUNET `github.com/SUNET/vc/pkg/vc20/crypto/jcs` in a container. As a last
  resort, use the W3C `vc-di-eddsa-test-suite` with a small HTTP shim around
  `trust`. Never weaken the tamper list to get a pass.
