# did:webvh v1.0

Spec: https://identity.foundation/didwebvh/v1.0/ (DIF Ratified Specification;
formerly did:tdw). DIF and ToIP named did:webvh and did:webplus the first two
"Recommended DID Methods" in June 2026 (https://blog.identity.foundation/two-recommended-did-methods/).
The editor's draft has moved toward a newer version: pin to v1.0.

Details below were read from the v1.0 spec on 2026-12-02. Parts of the spec not
captured (witness proof format, nextKeyHashes hash procedure, full did:web
parallel-publishing section) are marked **read the spec**.

## Identifier

- `did:webvh:{SCID}:{domain}[:{path segments}]`, lowercase method name.
- SCID: base58btc-encoded SHA-256 multihash, 46 characters.
- Port: `example.com%3A3000`. Colons separate path segments.
- DID document `id` is the bare DID (no path, query, fragment).

## DID → HTTPS

| DID | Log URL |
|---|---|
| `did:webvh:{SCID}:example.com` | `https://example.com/.well-known/did.jsonl` |
| `did:webvh:{SCID}:example.com:dids:issuer` | `https://example.com/dids/issuer/did.jsonl` |
| `did:webvh:{SCID}:example.com%3A3000:dids:issuer` | `https://example.com:3000/dids/issuer/did.jsonl` |

IDNA-process domains; percent-encode path segments; serve as `text/jsonl`.

## Log entry (one JSON object per line, whitespace removed)

| Field | Meaning |
|---|---|
| `versionId` | `<version number>-<entryHash>`; numbers start at 1, increment by 1 |
| `versionTime` | UTC ISO 8601; strictly later than the previous entry, ≤ ~5 min in the future |
| `parameters` | Settings for this and later entries (below) |
| `state` | The DID document at this version |
| `proof` | Data Integrity proof, `eddsa-jcs-2022`, `proofPurpose: assertionMethod`, by an active `updateKeys` key |

### Parameters

| Parameter | Rule |
|---|---|
| `method` | `"did:webvh:1.0"`; required in first entry; unknown → fail; downgrades rejected |
| `scid` | First entry only; must never appear later |
| `updateKeys` | Multikey public keys allowed to sign updates; required in first entry; `[]` when deactivating |
| `nextKeyHashes` | Pre-rotation commitments; default `[]` |
| `portable` | Only settable `true` in first entry; once `false`, can't re-enable; default `false`. Moving requires `alsoKnownAs` to contain the prior DID |
| `witness` | `{threshold, witnesses: [{id: did:key…, weight}]}`; default `{}`; unique IDs |
| `watchers` | URLs that agreed to monitor; default `[]` |
| `deactivated` | default `false` |
| `ttl` | cache seconds; default `3600`; `0` = no cache |

## Hashes

- **SCID**: build the preliminary first entry with `versionId: "{SCID}"` and
  `{SCID}` wherever the SCID will appear (parameters, DID document); JCS → SHA-256
  multihash → base58btc; replace every `{SCID}`. No literal `{SCID}` may remain.
- **entryHash**: remove `proof`; set `versionId` to the predecessor's `versionId`
  (or the SCID for entry 1); JCS → SHA-256 multihash → base58btc.

Note how close this is to Trust Graph's own primitives: JCS (`canonical.rs`), SHA-256
multihash base58btc (`id.rs`, `Qm…` form) and eddsa-jcs-2022 (`credential.rs`).

## Rotation and pre-rotation

- Rotation = append an entry whose `updateKeys` changes, signed by a currently
  authorized key.
- Pre-rotation is active while `nextKeyHashes` is non-empty: every entry must
  explicitly include `updateKeys` and `nextKeyHashes` (no inheritance), and every
  new `updateKeys` key must hash to a value in the previous entry's
  `nextKeyHashes`. Extra unused hashes are fine. `[]` turns it off.
- The hash procedure for `nextKeyHashes`: **read the spec**.
- Recommendation for `trust`: turn pre-rotation on by default and keep the next
  key's secret in the keystore under a derived name (proposal).

## Witnesses

- `did-witness.json` beside `did.jsonl`; must be published **before** the log
  update; proofs use eddsa-jcs-2022. Proof file format: **read the spec**.
- `trust` could act as a witness for others later (it already signs with
  eddsa-jcs-2022). Not in the first integration.

## did:web compatibility

Publish `did.json` (generated from the latest `state`) at the same location so
did:web resolvers work. It loses verifiable history. Details: **read the spec**.

## Proposed `trust` UX (decide in the issue)

```sh
trust key new alice-web --method webvh --domain alice.example [--path dids:alice]
trust key publish alice-web --out ./site      # writes .well-known/did.jsonl (+ did.json, did-witness.json)
trust key rotate alice-web                    # appends a log entry; pre-rotation by default
trust resolve did:webvh:Qm…:alice.example      # fetch, verify full log, print DID document
trust atom … --sign --key alice-web           # verificationMethod = did:webvh:…#<key-id>
```

Linking an existing did:key: `alsoKnownAs` in the webvh DID document, plus a signed
Trust Atom from the did:key vouching for the webvh DID (research suggestion).

Feed discovery (backlog: signed HTTPS feeds): a `service` entry, e.g. type
`TrustGraphFeed`, in the DID document (standard DID Core service-endpoint usage;
the type name is a proposal).

## Open questions before coding (spike)

- Does `didwebvh-rs` 0.8.5 bring its own JCS / eddsa-jcs-2022 implementation, and
  does it depend on `ssi` or Affinidi crates? (research gap)
- Does it pull an async runtime or HTTP client into the build, and can resolution be
  separated from validation so validation can stay pure? If not, use it only in the
  CLI crate and write a pure log validator in core, with `didwebvh-rs` as a
  differential-testing oracle.
- License tree under `cargo deny` (crate itself is Apache-2.0).
- Cross-check: entries produced by `trust` validate in `didwebvh-rs`, and vice versa
  (L5 independent verification).
