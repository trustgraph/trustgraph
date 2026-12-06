# eddsa-jcs-2022 in detail

Source: W3C "Data Integrity EdDSA Cryptosuites v1.0", Recommendation 15 May 2025,
https://www.w3.org/TR/2025/REC-vc-di-eddsa-20250515/ §3.3, cross-checked against
`crates/trustgraph-core/src/credential.rs`.

## Create proof

| Step | Spec (§3.3) | trustgraph-core |
|---|---|---|
| Proof options | `type: DataIntegrityProof`, `cryptosuite: eddsa-jcs-2022`, `created` (optional, XML Schema datetime), `verificationMethod`, `proofPurpose` | `sign()` builds them; `created` rounded to whole seconds with `jiff` |
| `@context` | If the document has `@context`, copy it into the proof (Create Proof step 2; skipping it "can cause interoperability failures") | copied when present |
| Proof configuration | Validate type/cryptosuite/created, else `PROOF_GENERATION_ERROR`; JCS-canonicalize | `hash_data` canonicalizes the proof map |
| Transformation | JCS (RFC 8785) of the unsecured document, UTF-8 | `canonical::to_string(document)` |
| Hashing | `proofConfigHash = SHA-256(canonical proof config)`; `transformedDocumentHash = SHA-256(canonical document)`; `hashData = proofConfigHash ‖ transformedDocumentHash` (64 bytes) | `hash_data`: proof first, document second |
| Serialization | Ed25519 (pure EdDSA, RFC 8032) over `hashData`; 64-byte signature; `proofValue` = multibase base58btc (`z`) | `keypair.sign(&hash_data(..))`, `format!("z{}", bs58…)` |

## Verify proof

1. Remove `proof` from the document; remove `proofValue` from the proof.
2. Wrong `type`/`cryptosuite` → error (`PROOF_VERIFICATION_ERROR` in this suite;
   the RDFC suite uses `PROOF_TRANSFORMATION_ERROR`).
3. If the proof has `@context`, the document's `@context` must **start with** the
   same values in the same order (Verify Proof step 4). trustgraph-core implements
   this as a list-prefix check.
4. Multibase-decode `proofValue`; obtain the public key from `verificationMethod`
   (via Controlled Identifiers / DID resolution; did:key decodes locally).
5. Recompute `hashData`; Ed25519-verify.

trustgraph-core is stricter than the spec in places (by design, keep it):
`proofPurpose` must be `assertionMethod`; `proof` must be a single object (no proof
sets/chains); `verificationMethod` must be a did:key whose fragment repeats the key.

## Multikey (spec §2.1.1)

- `publicKeyMultibase` starts with `z` (base58btc); binary prefix must be `0xed01`;
  any other prefix is an error. Encoded keys begin `z6Mk`.
- `secretKeyMultibase` prefix `0x8026` (`keys.rs` `ED25519_PRIV`) → `z3u2…`.
- Spec example verificationMethod (Example 33):
  `did:key:z6MkrJVnaZkeFzdQyMZu1cgjg7k1pZZ6pvBQ7XJPt4swbTQ2#z6MkrJVnaZkeFzdQyMZu1cgjg7k1pZZ6pvBQ7XJPt4swbTQ2`

## VCDM 2.0 points that matter here

- `@context` is required; first entry must be `https://www.w3.org/ns/credentials/v2`.
  JCS verifiers never dereference contexts, but JSON-LD-aware tools do, so the Trust
  Graph context (`https://trustgraph.net/ns/v1`) must be **published, static,
  versioned and immutable** before 1.0 (roadmap Phase 1; open decision #2 on the URL).
  It must define `TrustAtomCredential`, `content`, `value`, `extra`.
- `issuer` SHOULD dereference to a controlled identifier document (did:key and
  did:webvh documents already follow Controlled Identifiers v1.0).
- `validFrom`/`validUntil` replace VC 1.1's `issuanceDate`/`expirationDate`.
- `credentialSchema` with type `JsonSchema` is the standard hook for the JSON Schema
  (research recommendation; schema generated from Rust types with `schemars`).
- `credentialStatus` carries a `BitstringStatusListEntry` (see
  `bitstring-status-list.md`).
- `from_credential` accepts `issuer` as a string or an object with `id`.

## Adding a field to signed output: the safe procedure

Adding `id`, `credentialSchema` or `credentialStatus` changes the signed bytes.

1. Write the plan; label it signing code (human-gated).
2. Decide whether the field is part of the **atom** (changes the content ID) or only
   of the **credential envelope** (content ID unchanged). `id` / `credentialSchema` /
   `credentialStatus` belong to the envelope; keep `TrustAtom` and its ID stable.
3. `from_credential` must keep ignoring envelope fields it does not map, and
   `verify` must keep covering them (they are inside the signed document).
4. Old credentials (without the field) must still verify: add a fixture of a
   pre-change signed credential (new golden file, never edit an old one).
5. Re-run the W3C vector tests unchanged, the L5 cross-implementation check, and
   `scripts/check-core-purity.sh`.
6. Update `bindings/trustgraph.d.ts` and the JS smoke test if `api` output changes.
