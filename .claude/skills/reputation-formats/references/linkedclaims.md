# LinkedClaims (DIF Labs)

https://identity.foundation/labs-linkedclaims/ ; repo
https://github.com/decentralized-identity/labs-linkedclaims. **Status: Draft** (no
date shown). Editors Golda Velez, Andor Kesselman; authors Golda Velez, Agnes
Koinange, Phil Long. Companion paper "Addressability as the Missing Link (In the Web
of Trust)"; RWOT11 (2023) paper "Composing Credentials via LinkedClaims and
Cryptographic Binding". linkedclaims.com runs LinkedClaims on the AT Protocol and
LinkedTrust offers an SDK.

LinkedClaims is the spec most philosophically aligned with Trust Atoms. Declaring a
**Trust Graph LinkedClaim profile** is close to free and is a concrete "play nice
with the LinkedTrust ecosystem" deliverable.

## Requirements (from the spec text)

**MUST:** a subject that can be any valid URI; an identifier that is a well-formed
URI (URN acceptable); be cryptographically signed (e.g. with a DID).

**SHOULD:** retrievable deterministic machine-readable content at its URI; a date
inside the signed data; evidence (links/attachments, optionally hashlinked); a
URI-addressable signer.

**MAY:** narrative statement; a subject that is itself a claim; be a W3C VC; a way
for the signer to mutate or revoke; inbox/reply-to; separate published and effective
dates; public or access-controlled.

The spec "introduces the concept of a LinkedClaim profile" but **does not define
any profile or say what a profile must declare**. Its examples use (not a formal
vocabulary): `id`, `type: "LinkedClaim"`, `subject` (minimal example) or `object`
(advanced example; the difference is unexplained), `statement`, `effectiveDate`,
`intendedAudience`, `source` {`type`, `id`, `digestMultibase`, `dateObserved`,
`howKnown`, `retrieveFrom`}, `respondAt`, `aspect`, `confidence` (0.95), `proof`.

## How a signed Trust Atom measures up today

| Requirement | Trust Atom credential today | Gap / fix |
|---|---|---|
| MUST subject is a URI | `credentialSubject.id` = `target` (DID or URL) | `target` may be any string (no whitespace). Profile: require a URI; non-URI targets are not LinkedClaims |
| MUST claim has a URI id | **no credential `id`** | Add `id` to the credential envelope (signing code change). Candidate forms (research): `https://<feed>/atoms/<Qm…>`, `urn:multihash:<…>`, or `hl:` hashlink. Decide; note the atom ID covers the atom, not the envelope |
| MUST signed | eddsa-jcs-2022 proof | ✓ |
| SHOULD retrievable content | none until signed feeds | Signed HTTPS feeds (backlog) make `https://…/atoms/<id>` resolvable |
| SHOULD signed date | `validFrom` (if timestamp) and `proof.created` | ✓ when timestamp present; profile: require timestamp |
| SHOULD evidence | none | optional `extra` convention, e.g. `extra.evidence=<url>` (proposal) |
| SHOULD URI-addressable signer | `issuer` = did:key / did:webvh | ✓ |
| MAY revoke | Bitstring Status List + retraction atoms (backlog) | ✓ once shipped |
| MAY subject is a claim | target can be `urn:…`/URL of another atom | ✓ by convention |

## Proposed profile mapping (one page, published with the JSON-LD context)

| LinkedClaim term | Trust Atom |
|---|---|
| claim `id` | credential `id` (to add) derived from atom ID |
| `subject` / `object` | `credentialSubject.id` (target) |
| signer / issuer | `issuer` (source) |
| `aspect` | `content` |
| `confidence` / score | `value` (note: −1..1; LinkedClaims examples show 0..1 `confidence`. Profile must state the scale explicitly) |
| `effectiveDate` | `validFrom` (timestamp) |
| `statement` | `extra.statement` (proposal) |
| `source.howKnown` etc. | `extra` keys (proposal) |
| `proof` | eddsa-jcs-2022 `proof` |

Mapping direction: **atom → LinkedClaim is near-lossless** if the Trust Graph VC
itself is declared a LinkedClaim under the profile (no conversion needed, just the
`id` and the profile doc). A `trust convert --to linkedclaim` that emits a
`type: "LinkedClaim"` object in the spec's example shape would be a lossy
re-shaping that drops the proof unless re-signed; prefer the profile approach.

## Open questions

- Which term LinkedTrust's SDK actually reads for the subject (`subject` vs
  `object`) and for the score. Check the SDK/linkedclaims.com before shipping a
  converter (not verified).
- Whether LinkedTrust consumers accept DID-signed VCs with eddsa-jcs-2022 (spec
  says "MAY be a VC"; not verified in practice).
