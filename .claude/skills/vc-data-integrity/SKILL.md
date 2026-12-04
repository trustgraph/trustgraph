---
name: vc-data-integrity
description: W3C Verifiable Credentials 2.0, Data Integrity proofs and the eddsa-jcs-2022 cryptosuite as implemented in trustgraph-core (credential.rs, keys.rs, canonical.rs, id.rs). Use when touching signing or verification code, `trust sign`/`trust verify`/`trust convert`, proof options, JCS / RFC 8785 canonicalization, hashData, proofValue, multibase, Multikey, did:key verificationMethod, the W3C test vectors, the @context / JSON-LD context, credentialSchema, credentialStatus, Bitstring Status List and revocation, or when someone suggests replacing the signer with spruceid ssi, didkit or another VC library.
---

# VC 2.0 + Data Integrity + eddsa-jcs-2022 in trustgraph-core

All three specs are **W3C Recommendations (15 May 2025)**:
VCDM 2.0 https://www.w3.org/TR/vc-data-model-2.0/,
Data Integrity 1.0 https://www.w3.org/TR/vc-data-integrity/,
EdDSA Cryptosuites v1.0 https://www.w3.org/TR/vc-di-eddsa/ (`eddsa-jcs-2022`, §3.3).

> **Risk class: signing code, human-gated.** Any change to what is signed, how it
> is hashed, or what `verify` accepts needs a human-approved plan and review. The
> W3C vectors and verification tests are protected oracle paths: never edit them
> to make a change pass.

## What a signed Trust Atom looks like

`credential::to_credential` maps atom → VC; `credential::sign` adds the proof.

```json
{
  "@context": ["https://www.w3.org/ns/credentials/v2", "https://trustgraph.net/ns/v1"],
  "type": ["VerifiableCredential", "TrustAtomCredential"],
  "issuer": "did:key:z6Mk…",                       // atom.source
  "validFrom": "2024-05-01T12:00:00Z",             // atom.timestamp (optional)
  "credentialSubject": {
    "id": "https://example.com/sushi-bar",         // atom.target
    "content": "sushi", "value": "0.9",            // value is a decimal STRING
    "extra": { "k": "v" }                          // only if non-empty
  },
  "proof": {
    "type": "DataIntegrityProof",
    "cryptosuite": "eddsa-jcs-2022",
    "created": "2024-05-01T12:00:01Z",             // truncated to whole seconds
    "verificationMethod": "did:key:z6Mk…#z6Mk…",
    "proofPurpose": "assertionMethod",
    "@context": [ …copied from the document… ],
    "proofValue": "z…"                             // base58btc multibase, 64-byte Ed25519 sig
  }
}
```

There is no credential `id`, no `credentialSchema` and no `credentialStatus` yet;
those are backlog items. `https://trustgraph.net/ns/v1` is a **provisional,
unpublished** context (`TRUSTGRAPH_CONTEXT` in credential.rs).

## The algorithm (eddsa-jcs-2022, as in `credential.rs`)

1. Proof config = `{type, cryptosuite, created, verificationMethod, proofPurpose}`
   plus the document's `@context` copied in (spec Create Proof step 2: always do it).
2. `hashData = SHA-256(JCS(proofConfig)) || SHA-256(JCS(document-without-proof))`:
   **proof-config hash first**, 64 bytes total (`hash_data`).
3. Signature = pure Ed25519 (RFC 8032) over `hashData`. No prehash.
4. `proofValue = "z" + base58btc(signature)`.
5. Verify: strip `proof`, strip `proofValue`, check type/cryptosuite/purpose,
   check proof `@context` is a **prefix** of the document `@context`, resolve the
   key from `verificationMethod`, recompute `hashData`, verify.
6. `verify_atom` additionally requires `issuer == signer DID`. Without this check
   anyone can re-sign someone else's claim (see `rejects_credential_signed_by_someone_other_than_the_issuer`).

JCS is `serde_json_canonicalizer` 0.3 via `canonical::to_string` (not `serde_jcs`).

## Keys and identifiers

- Ed25519 public Multikey: multicodec `0xed01` → `z6Mk…`. Secret: `0x8026` →
  `z3u2…` (`secretKeyMultibase`; spec: must not be exported by default; the CLI
  only does so via `trust key export`).
- did:key `verificationMethod` = `did:key:<mb>#<mb>`. `Did::from_str` accepts only
  `did:key` and a fragment equal to the key. **Any new DID method means
  generalizing this** (see the `did-methods` skill).
- Content ID = SHA2-256 multihash (`0x12 0x20`) of **JCS(atom)**, base58btc (`Qm…`).
  It covers the atom only, not the credential or proof: re-signing the same atom
  yields the same ID.

## Test vectors

- The spec's Appendix B.3 "Representation: eddsa-jcs-2022" (Examples 29–39 in the
  Rec): keys, canonical credential, both hashes, combined hash, signature, signed
  credential. https://www.w3.org/TR/vc-di-eddsa/#representation-eddsa-jcs-2022
- Spec repo https://github.com/w3c/vc-di-eddsa/ and implementation report
  https://w3c.github.io/vc-di-eddsa-test-suite/ (exact vector file paths in the repo
  not verified).
- trustgraph-core tests: `reproduces_w3c_test_vector_hashes`,
  `reproduces_w3c_test_vector_signature`, `verifies_w3c_signed_credential_as_published`.
  The factory plan vendors these with a SHA-256 manifest under `tests/vectors/` (L2).
- L5 oracle: Digital Bazaar's eddsa-jcs-2022 JS package must verify `trust` output
  and vice versa. Spike first: it was last published Feb 2025.

## Library landscape: keep the in-house signer

- **spruceid `ssi` does NOT implement eddsa-jcs-2022.** `ssi-data-integrity-suites`
  0.4.0 has eddsa-rdfc-2022, eddsa-2022, ecdsa-rdfc-2019, ecdsa-sd-2023, bbs-2023,
  Ed25519Signature2018/2020, JsonWebSignature2020; no JCS suites (source inspection,
  2026-12-02). It is also heavy (JSON-LD/RDF stack).
- Use `ssi` 0.16.0 (Apache-2.0) **only** for verifying *foreign* credentials
  (eddsa-rdfc-2022, ecdsa, JWT-VC) and DID resolution, behind an optional CLI
  feature (e.g. `interop`), never in `trustgraph-core`.
- Goodwill item: upstream an `eddsa-jcs-2022` suite to spruceid/ssi.
- `didkit` (2023) and DIF `did-key` (2022) are stale; don't add them.

## Pitfalls checklist

See `references/pitfalls.md` for detail. Short form: hash order; copy `@context`
into the proof; whole-second `created`; issuer == signer; value as string; never
put floats in signed JSON; JCS ≠ "sorted keys"; single proof object only; do not
add fields to signed output casually (it changes every signature and golden file).

## References

- `references/eddsa-jcs-2022.md`: step-by-step algorithm, error codes, and how to
  add fields (credentialSchema, credentialStatus, id) safely.
- `references/bitstring-status-list.md`: revocation via Bitstring Status List v1.0
  and the signed-retraction pattern.
- `references/pitfalls.md`: interop and security pitfalls, with the test that
  guards each one.
