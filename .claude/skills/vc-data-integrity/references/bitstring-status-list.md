# Bitstring Status List v1.0 (revocation)

W3C Recommendation, 15 May 2025: https://www.w3.org/TR/vc-bitstring-status-list/.
Replaces StatusList2021. Field names below are from the Rec text.

## The entry inside each signed atom (`credentialStatus`)

```json
"credentialStatus": {
  "type": "BitstringStatusListEntry",
  "statusPurpose": "revocation",
  "statusListIndex": "94567",
  "statusListCredential": "https://alice.example/trust/status/1"
}
```

| Field | Rule |
|---|---|
| `type` | `BitstringStatusListEntry` |
| `statusPurpose` | `revocation` (not reversible), `suspension` (reversible), `refresh`, `message` |
| `statusListIndex` | base-10 **string** integer ≥ 0; spec recommends random assignment (herd privacy) |
| `statusListCredential` | URL of the status list credential |
| `statusSize` | optional, default 1 bit; if > 1, `statusMessage` is required |
| `id` | optional; must not equal the status list URL |

## The status list credential (published next to the feed)

```json
{
  "@context": ["https://www.w3.org/ns/credentials/v2"],
  "id": "https://alice.example/trust/status/1",
  "type": ["VerifiableCredential", "BitstringStatusListCredential"],
  "issuer": "did:…",
  "validFrom": "…",
  "credentialSubject": {
    "type": "BitstringStatusList",
    "statusPurpose": "revocation",
    "encodedList": "uH4sI…"
  },
  "proof": { …eddsa-jcs-2022, same signer as the atoms… }
}
```

Optional `credentialSubject.ttl` is milliseconds before a refresh should be tried.

## encodedList

1. Bitstring of at least **16 KB = 131,072 bits**, all zero.
2. Set bit `statusListIndex × statusSize`. **Index 0 is the left-most bit**
   (most significant bit of byte 0).
3. GZIP (RFC 1952).
4. Multibase **base64url, no padding** (prefix `u`, as in the spec's examples).

A sparse list compresses to a few hundred bytes. Generation is ~100 lines in-house
(`flate2` or similar for gzip + base64url): do it in the CLI crate or as a pure
function in core that takes/returns bytes (gzip is pure computation, but check the
core-purity script's dependency list before adding a crate to core).

## Validation algorithm (summary)

1. Read `statusPurpose`, `statusListIndex` from the entry.
2. Dereference `statusListCredential` and verify its proofs
   (`STATUS_RETRIEVAL_ERROR`, `STATUS_VERIFICATION_ERROR`). **Network I/O: CLI only.**
3. Entry purpose must match one of the list's purposes.
4. Decode `encodedList` (base64url → gunzip).
5. Fewer than the minimum entries (131,072 unless an ecosystem spec sets a lower
   bound) → `STATUS_LIST_LENGTH_ERROR`.
6. Read the bit; out of range → `RANGE_ERROR`.
7. Status 0 = valid.

The list issuer must be the atom issuer (otherwise a third party could "revoke").

## Trust Graph design (from the research)

- `trust revoke <atom-id>` does **both**: (a) flips the bit in the issuer's
  `BitstringStatusListCredential` and re-signs it, and (b) emits a **signed
  retraction / supersede atom** into the feed. For a reputation system the
  supersede path matters at least as much: the lens already prefers a source's
  latest rating per target and content, so a newer atom (e.g. value 0) is a natural
  update. A retraction marker convention (e.g. an `extra` key) is a design decision
  for the issue.
- `trust verify` checks `credentialStatus` when present. Offline-first: verification
  without network must still work and report status as "unchecked" rather than
  failing; a flag opts into fetching. (Proposal; decide in the issue.)
- Index allocation: random, stored in the local store so the same index is never
  reused.
- `ssi-status` 0.8.1 (Apache-2.0) implements Bitstring Status List and Token Status
  List; use it only to cross-check or verify third-party lists, not as the generator.
- Test with: a vendored example list from the spec (L2 protected), property tests
  (set bit i → only bit i reads 1 after round trip), and a tamper test on the list
  credential.
