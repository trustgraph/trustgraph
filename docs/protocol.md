# Trust Graph protocol, v1

**Status:** v1, locked. This document is normative. The key words MUST,
MUST NOT, SHOULD, SHOULD NOT and MAY are to be read as in
[RFC 2119](https://www.rfc-editor.org/rfc/rfc2119) and
[RFC 8174](https://www.rfc-editor.org/rfc/rfc8174) when they appear in
capitals.

**Reference implementation:** [`trustgraph-core`](../crates/trustgraph-core)
(Rust), exposed as the `trust` CLI and the `@trustgraph/trustgraph-wasm` and
`@trustgraph/trustgraph` npm packages.

**Machine-readable artifacts:**

| What | Published at | In this repo |
|---|---|---|
| JSON-LD context | `https://trustgraph.net/ns/v1` | [`schema/v1/context.jsonld`](../schema/v1/context.jsonld) |
| Vocabulary | `https://trustgraph.net/ns` | [`schema/v1/index.html`](../schema/v1/index.html), [`schema/v1/vocab.jsonld`](../schema/v1/vocab.jsonld) |
| JSON Schema, atom | `https://trustgraph.net/schemas/v1/trust-atom.schema.json` | [`schema/v1/trust-atom.schema.json`](../schema/v1/trust-atom.schema.json) |
| JSON Schema, credential | `https://trustgraph.net/schemas/v1/trust-atom-credential.schema.json` | [`schema/v1/trust-atom-credential.schema.json`](../schema/v1/trust-atom-credential.schema.json) |
| Test vectors | | [`test-vectors/v1/`](../test-vectors/v1) |

The design choices below are explained, with sources, in the
[standards review](research/2026-10-standards.md) (October 2026).

## 1. Overview

A **Trust Atom** is one statement: *source* trusts *target*, about
*content*, this much (*value*, from `-1` to `1`). Atoms are plain JSON. Signed,
an atom becomes a **Trust Atom credential**: a
[W3C Verifiable Credential 2.0](https://www.w3.org/TR/vc-data-model-2.0/)
secured with the [`eddsa-jcs-2022`](https://www.w3.org/TR/vc-di-eddsa/#eddsa-jcs-2022)
Data Integrity cryptosuite, using the issuer's own `did:key`. Everything is
identified by content: an atom by the hash of its canonical JSON, a
credential by the hash of its canonical JSON.

There is no global score. Consumers combine atoms from the point of view of
one agent (the **Agent Lens**); how they do it is outside this document,
except for supersession (§6), which every consumer MUST apply.

## 2. Trust Atoms

An atom is a JSON object with these members, and no others:

| Member | Required | Type | Meaning |
|---|---|---|---|
| `source` | yes | absolute URI | Who makes the statement. Usually a DID (`did:key:z6Mk…`). Signed atoms are issued by a `did:key`. |
| `target` | yes | absolute URI | What the statement is about: a DID, an `https:` URL, a `urn:`, an `at://` URI, or `ipfs://<ID>` for statements about statements. |
| `content` | no | string | What the trust is about: a topic, comma-separated tags, or (preferably, for machine use) a URI. |
| `value` | no | decimal string | How much: §3. |
| `timestamp` | no (yes once signed) | RFC 3339 date-time, UTC | When the statement was made. |
| `replaces` | no | `ipfs://` + credential ID | The credential this statement supersedes: §6. |
| `extra` | no | object of strings | Application-specific fields. |

Rules:

- `source` and `target` MUST be absolute URIs: a scheme (a letter, then
  letters, digits, `+`, `-` or `.`), a colon, and at least one more
  character, with no whitespace or control characters. They MUST differ.
- `content`, if present, MUST be non-empty and MUST NOT contain control
  characters. Consumers match topics case-insensitively against the whole
  content or any of its comma-separated tags.
- `timestamp` is written in UTC with a `Z` suffix (e.g.
  `2026-10-08T12:00:00Z`). Implementations MAY accept other RFC 3339 offsets
  on input and MUST write `Z`.
- `extra` keys MUST be non-empty, and values MUST be strings. (Numbers are
  excluded in v1 so that every implementation canonicalizes them
  identically; a later minor version may relax this.)
- Unknown members MUST be rejected.

Example (`test-vectors/v1/basic/atom.json`):

```json
{
  "source": "did:key:z6MkrJVnaZkeFzdQyMZu1cgjg7k1pZZ6pvBQ7XJPt4swbTQ2",
  "target": "did:web:alice.example",
  "content": "rust code review",
  "value": "0.8",
  "timestamp": "2026-10-08T12:00:00Z",
  "extra": {
    "via": "meetup"
  }
}
```

## 3. Values

A value is a decimal number in the closed range **`-1..=1`**:

- `1`: full trust (or the best rating on any scale);
- `0`: neutral, no opinion either way;
- `-1`: full distrust.

Negative values express distrust. Data on a `0..1` scale (as in early
Trust Graph documents, or RFC 7071 reputons) is still valid, because
`0..1` is inside `-1..=1`. Ratings on other scales map linearly:
`(rating - worst) / (best - worst)` gives `0..=1` (so 4 of 5 stars is `0.8`).

Values are exact decimals, **rounded to nine decimal places** (half away
from zero). They are written as JSON **strings** in canonical form, so that
they hash identically in every language:

- no exponent, no `+`, no leading zeros, no trailing zeros after the point,
  no trailing point;
- a leading `0` before the point when the magnitude is below one;
- zero is `0` (never `-0`).

So: `1`, `0.9`, `-0.25`, `0.000000001`. Not: `1.0`, `.9`, `0.90`, `9e-1`,
`+1`, `-0`. The regular expression `^(-?1|0|-?0\.[0-9]{0,8}[1-9])$` matches
exactly the canonical values.

Implementations MAY accept numbers and non-canonical strings when reading
plain atoms, and MUST then write the canonical form. Signed credentials
MUST carry canonical strings (§4).

In JSON-LD the value is an `xsd:decimal`.

## 4. Trust Atom credentials

### 4.1 Mapping

| Atom | Credential |
|---|---|
| `source` | `issuer` |
| `target` | `credentialSubject.id` |
| `content` | `credentialSubject.content` |
| `value` | `credentialSubject.value` |
| `extra` | `credentialSubject.extra` |
| `replaces` | `credentialSubject.replaces` |
| `timestamp` | `validFrom` |

### 4.2 The v1 profile

A Trust Atom credential MUST have exactly this shape. Verifiers MUST reject
anything else, even when the signature is valid.

- `@context` MUST be exactly
  `["https://www.w3.org/ns/credentials/v2", "https://trustgraph.net/ns/v1"]`,
  in that order.
- `type` MUST be `["VerifiableCredential", "TrustAtomCredential"]`
  (verifiers accept either order; issuers write this one).
- `issuer` MUST be a string: the source URI. In a signed credential it is a
  DID: a `did:key`, or a `did:web` or `did:webvh` (see
  [identity](identity.md)).
- `validFrom` MUST be present in a signed credential. It is an XML Schema
  `dateTimeStamp` (RFC 3339 with a time zone). Issuers write UTC with `Z`.
- `credentialSubject` MUST be a single object with an `id` (the target,
  an absolute URI) and optionally `content`, `value` (a canonical decimal
  **string**), `extra` (an object of strings) and `replaces` (exactly
  `ipfs://bafkrei…`). It MUST NOT have other members.
- The credential MAY have `name` and `description` (strings), and
  `credentialSchema` and `relatedResource` (an object or array of objects
  with `id` and only `type`, `digestSRI`, `digestMultibase` or `mediaType`).
  These are covered by the signature but are not part of the atom.
- The credential MUST NOT have any other member. In particular there is
  no credential `id` (a credential is named by its CID, §5), and no
  `validUntil`, `credentialStatus` or `evidence` in v1.
- The atom it holds MUST be valid (§2).

Because every member is defined by the two contexts, a JSON-LD processor in
safe mode finds no undefined terms (§8).

### 4.3 Proof

- `proof` is one `DataIntegrityProof` with `cryptosuite: "eddsa-jcs-2022"`,
  `proofPurpose: "assertionMethod"`, `created`, a copy of the document's
  `@context`, and `proofValue` (`z` + base58btc of the 64-byte Ed25519
  signature), computed as the
  [`eddsa-jcs-2022`](https://www.w3.org/TR/vc-di-eddsa/#eddsa-jcs-2022)
  specification defines:
  `proofValue = Ed25519(SHA-256(JCS(proof options)) || SHA-256(JCS(credential)))`.
- `verificationMethod` MUST be an absolute DID URL whose DID equals
  `issuer`, naming a
  [Controlled Identifiers 1.0](https://www.w3.org/TR/cid-1.0/#Multikey)
  `Multikey`. For a `did:key` issuer it is `did:key:z6Mk…#z6Mk…`, the same
  key twice. For a `did:web` or `did:webvh` issuer it MUST be listed under
  `assertionMethod` in the issuer's DID document (for `did:webvh`, the
  version in force at the proof's `created` time, or at `validFrom` if that
  is later; in a proof set, `created` is the `eddsa-jcs-2022` proof's).
  Everything else in this section and §4.2 applies unchanged whatever the
  DID method.
- `proof` MAY instead be a proof set (an array). Exactly one member MUST be
  an `eddsa-jcs-2022` proof as above; verifiers MUST ignore, and preserve,
  proofs from other suites.
- The proof MAY carry the other Data Integrity proof options (`id`,
  `expires`, `domain`, `challenge`, `nonce`) and no other members.
- Issuers SHOULD truncate `created` to whole seconds. An issuer signing an
  atom with no timestamp MUST set `validFrom` (the reference implementation
  uses `created`).

Verifying a `did:key` credential needs no network: the DID is the public
key, and the DID document is derived from it (`resolveDidKey()` in the API
returns it for JSON-LD document loaders). `did:web` and `did:webvh` issuers
need their DID document or log, fetched by the caller (`verifyWith()`).

### 4.4 Example

`test-vectors/v1/basic/credential.signed.json`, signed with the W3C
`vc-di-eddsa` specification's test key (`z3u2en7t…`, in
[`test-vectors/v1/key.json`](../test-vectors/v1/key.json)):

```json
{
  "@context": [
    "https://www.w3.org/ns/credentials/v2",
    "https://trustgraph.net/ns/v1"
  ],
  "type": [
    "VerifiableCredential",
    "TrustAtomCredential"
  ],
  "issuer": "did:key:z6MkrJVnaZkeFzdQyMZu1cgjg7k1pZZ6pvBQ7XJPt4swbTQ2",
  "validFrom": "2026-10-08T12:00:00Z",
  "credentialSubject": {
    "id": "did:web:alice.example",
    "content": "rust code review",
    "value": "0.8",
    "extra": {
      "via": "meetup"
    }
  },
  "proof": {
    "type": "DataIntegrityProof",
    "cryptosuite": "eddsa-jcs-2022",
    "created": "2026-10-08T12:00:01Z",
    "verificationMethod": "did:key:z6MkrJVnaZkeFzdQyMZu1cgjg7k1pZZ6pvBQ7XJPt4swbTQ2#z6MkrJVnaZkeFzdQyMZu1cgjg7k1pZZ6pvBQ7XJPt4swbTQ2",
    "proofPurpose": "assertionMethod",
    "@context": [
      "https://www.w3.org/ns/credentials/v2",
      "https://trustgraph.net/ns/v1"
    ],
    "proofValue": "z4ukxc98pYNwSjgPAgnkcurmYECqEQKdKkgX8eSck1SCv2e9cJRaHnhHoh5Xo8x3AmnVGfWsikDJzMyr9k7ee1Upb"
  }
}
```

This exact credential was produced independently by the reference
implementation, by a separate Python script, and by Digital Bazaar's
`@digitalbazaar/vc` with `@digitalbazaar/eddsa-jcs-2022-cryptosuite`.

## 5. Identifiers

Trust Graph IDs are **CIDv1** in the [DASL CID](https://dasl.ing/cid.html)
profile: version `0x01`, codec `raw` (`0x55`), a SHA2-256 multihash
(`0x12 0x20` + 32 bytes), written in lowercase base32 (RFC 4648, no padding)
with the multibase prefix `b`. Every ID therefore starts with `bafkrei` and
is 59 characters long. It is the CID that
`ipfs add --cid-version=1 --raw-leaves` gives for the same bytes, so IDs can
be fetched from IPFS if someone pins the bytes.

There are two IDs:

- The **atom ID** is the CID of the atom's canonical JSON
  ([RFC 8785](https://www.rfc-editor.org/rfc/rfc8785) JCS) in its native
  shape (§2). It names the *statement*: the same atom has the same atom ID
  whether it is plain, signed, or signed again.
- The **credential ID** is the CID of the canonical JSON of the whole
  credential, proof included. It names one exact *signed artifact*. `replaces`
  points to credential IDs, because only signed things can be withdrawn
  verifiably.

*Note (informative).* IDs hash bytes, and JCS does not normalize Unicode.
Text that looks the same in two Unicode normalization forms (`café` as NFC
`U+00E9`, or as NFD `e` + `U+0301`) gives two different atom IDs. This is by
design: an ID names the exact bytes that were written. A writer that wants
one ID per text can normalize the text (to NFC, say) when it writes the atom;
nothing normalizes when an ID is computed or checked.

Where an IRI is needed (`replaces`, or a `target` that is itself an atom or
credential), the form is `ipfs://bafkrei…`. A bare CID is not an IRI.

**Legacy IDs.** Before v1, IDs were printed as a base58btc SHA2-256
multihash (`Qm…`). In IPFS a `Qm…` string means a CIDv0 `dag-pb` node, which
misdescribes raw JSON bytes, so v1 does not emit them. Implementations MUST
accept a legacy `Qm…` ID anywhere an ID is read and treat it as the CID with
the same digest (the conversion is lossless). For example,
`QmRZgEeWhNXzRy9DvkU4HcogZC84G8MUMD4gcDMyt96ADK` is
`bafkreibp5flf6x6byawovc4b2ssxkdzlizomy7toryfuwdv3vhj2ngwrgy`.
Uppercase base32, other codecs (such as `dag-pb`) and other hash functions are
not Trust Graph IDs. Inside a signed credential, `replaces` MUST use the
`ipfs://bafkrei…` form.

## 6. Supersession

Statements change. Two rules decide which atoms are current; consumers MUST
apply both.

1. **Latest wins.** For one `source`, `target` and `content`, only the atom
   with the latest `timestamp` counts. (Atoms without a timestamp are
   older than any atom with one; atoms without a value state no degree of
   trust and do not take part.) To neutralise a rating, publish a newer atom
   with `value` `0`; to withdraw it entirely, use rule 2.
2. **Explicit replacement.** A signed atom whose `replaces` is
   `ipfs://<credential ID>` withdraws that credential, if and only if the
   same issuer signed it. This covers corrections that change the target
   or the content, which rule 1 cannot. A replaced credential is ignored
   whatever its timestamp. Unsigned atoms cannot replace anything, and
   `replaces` pointing at another issuer's credential has no effect.

Stores SHOULD keep replaced credentials (they are still valid signatures)
and apply supersession when reading.

## 7. Feeds

A **feed** publishes one issuer's signed atoms as two static files in one
directory, so that any web host can serve them and readers need trust only
the signatures. The reference implementation's `trust publish`, `follow` and
`pull` are described in [feeds.md](feeds.md).

- `atoms.ndjson`: Trust Atom credentials (§4), one per line, each a complete
  signed credential whose issuer is the feed's owner. Blank lines are
  ignored.
- `index.json`: a **feed credential**, next to it (a reader replaces the last
  path segment of the index URL with `atoms.ndjson`). A domain MAY publish
  its feed at `/.well-known/trust/index.json`.

A feed credential is a VC 2.0 credential in the same strict profile as
Trust Atom credentials:

- `@context` is exactly `["https://www.w3.org/ns/credentials/v2",
  "https://trustgraph.net/ns/v1"]`.
- `type` is exactly `["VerifiableCredential", "TrustFeedCredential"]`.
- `issuer` is the owner's DID; `validFrom` (required) is when the feed was
  published, RFC 3339 in whole seconds.
- `credentialSubject` is one object with exactly `id` (the owner's DID
  again: a feed is its owner's statement about itself), `atomCount` (a JSON
  integer, the number of credentials in `atoms.ndjson`) and `atomsDigest`
  (the CIDv1, §5, of the exact bytes of `atoms.ndjson`).
- No other members, and the same proof as §4.3, by the owner.

```json
{
  "@context": ["https://www.w3.org/ns/credentials/v2", "https://trustgraph.net/ns/v1"],
  "type": ["VerifiableCredential", "TrustFeedCredential"],
  "issuer": "did:key:z6MkrJVnaZkeFzdQyMZu1cgjg7k1pZZ6pvBQ7XJPt4swbTQ2",
  "validFrom": "2026-10-09T09:00:00Z",
  "credentialSubject": {
    "id": "did:key:z6MkrJVnaZkeFzdQyMZu1cgjg7k1pZZ6pvBQ7XJPt4swbTQ2",
    "atomCount": 3,
    "atomsDigest": "bafkreiapssb2dyzrnvcj6bkrydxsswxtezff4fqksksrhftd77uscir5ha"
  },
  "proof": { "type": "DataIntegrityProof", "cryptosuite": "eddsa-jcs-2022", "…": "…" }
}
```

A reader MUST accept a feed only if all of these hold, and otherwise MUST
reject all of it:

1. `index.json` is a feed credential as above, its proof verifies, and the
   proof's DID is the `issuer`.
2. The CID of the bytes of `atoms.ndjson` equals `atomsDigest`. A legacy
   `Qm…` digest MUST be accepted (§5).
3. Every line of `atoms.ndjson` is a Trust Atom credential that verifies
   (§4), issued by the feed's owner.
4. The number of credentials equals `atomCount`.

A reader that follows a feed SHOULD remember the owner and reject a later
index signed by anyone else, and SHOULD reject an index whose `validFrom` is
older than the last one it accepted, so an old copy can't be replayed.
Feeds carry credentials, not atoms, so supersession (§6) applies to them
like any other credentials. Pre-v1 feed indexes (`"type": "TrustFeedIndex"`)
are not feed credentials and MUST be rejected; their owners republish.

## 8. JSON-LD context and vocabulary

The context `https://trustgraph.net/ns/v1` is:

```json
{
  "@context": {
    "@version": 1.1,
    "@protected": true,
    "TrustAtomCredential": "https://trustgraph.net/ns#TrustAtomCredential",
    "TrustFeedCredential": "https://trustgraph.net/ns#TrustFeedCredential",
    "content": "https://trustgraph.net/ns#content",
    "value": {
      "@id": "https://trustgraph.net/ns#value",
      "@type": "http://www.w3.org/2001/XMLSchema#decimal"
    },
    "extra": {
      "@id": "https://trustgraph.net/ns#extra",
      "@type": "@json"
    },
    "replaces": {
      "@id": "https://trustgraph.net/ns#replaces",
      "@type": "@id"
    },
    "atomCount": {
      "@id": "https://trustgraph.net/ns#atomCount",
      "@type": "http://www.w3.org/2001/XMLSchema#nonNegativeInteger"
    },
    "atomsDigest": "https://trustgraph.net/ns#atomsDigest"
  }
}
```

- All terms are `@protected`, so no later context can redefine them, and
  none redefines a VC 2.0 term.
- Every term has a full IRI in the vocabulary namespace
  `https://trustgraph.net/ns#`, which is separate from the versioned context
  URL (as VC 2.0 separates `/ns/credentials/v2` from `/2018/credentials#`).
- `value` is an `xsd:decimal`; `extra` is an opaque JSON literal
  (`rdf:JSON`), so its keys are never undefined terms; `replaces` is an IRI.
- `TrustFeedCredential`, `atomCount` (an `xsd:nonNegativeInteger`) and
  `atomsDigest` are the feed credential's terms (§7).
- The W3C VC 2.0 context has no `@vocab`, so these definitions are what
  keeps every Trust Graph credential free of undefined terms.

**The context is immutable.** Its exact bytes are pinned by:

| Form | Digest |
|---|---|
| SHA-256 (hex) | `13c3ebf70e696e450e04f0e2ee1b467141489346229862c770c1b4fd0ff4531e` |
| `digestMultibase` | `uEiATw-v3DmluRQ4E8OLuG0ZxQUiTRiKYYsdwwbT9D_RTHg` |
| `digestSRI` | `sha256-E8Pr9w5pbkUOBPDi7htGcUFIk0YimGLHcMG0/Q/0Ux4=` |

Any change requires a new URL (`/ns/v2`). Implementations MUST NOT fetch
the context at verification time: they bundle it (the reference
implementation compiles it in) and, if they process JSON-LD, serve it from
a local document loader, as Data Integrity requires. An issuer MAY pin it in
a credential:

```json
"relatedResource": [{
  "id": "https://trustgraph.net/ns/v1",
  "mediaType": "application/ld+json",
  "digestMultibase": "uEiATw-v3DmluRQ4E8OLuG0ZxQUiTRiKYYsdwwbT9D_RTHg"
}]
```

The vocabulary is documented for people at `https://trustgraph.net/ns`
([`schema/v1/index.html`](../schema/v1/index.html)) and for machines in
[`schema/v1/vocab.jsonld`](../schema/v1/vocab.jsonld) (RDFS).

## 9. JSON Schema

The two [JSON Schema 2020-12](https://json-schema.org/draft/2020-12) schemas
describe atoms and credentials as Trust Graph writes them. They check
everything in §2–§5 that a schema can (canonical values, URIs, ID forms,
allowed members, `validFrom` on signed credentials), but not signatures,
issuer binding, or `source != target`. Issuers MAY reference the credential
schema:

```json
"credentialSchema": {
  "id": "https://trustgraph.net/schemas/v1/trust-atom-credential.schema.json",
  "type": "JsonSchema"
}
```

## 10. Conformance

An implementation conforms if it:

- produces byte-identical output for every file in
  [`test-vectors/v1/`](../test-vectors/v1) (atoms, canonical JSON, unsigned
  and signed credentials, IDs) from the inputs described there;
- verifies every credential in `basic/`, `minimal/` and `replaces/`, and
  rejects every credential in `invalid/` (the reasons are in
  `invalid/reasons.json`);
- verifies the feed in `feed/` (§7);
- accepts legacy `Qm…` IDs as described in §5.

The reference implementation checks all of this in `cargo test`, and CI
checks the interoperability claims against Digital Bazaar's VC libraries
([`tests/js/interop.mjs`](../tests/js/interop.mjs)): their verifier accepts
our credentials and feed credentials, ours accepts theirs, both produce
identical bytes, and JSON-LD safe mode finds no undefined terms. Their
verifier also rejects the `invalid/` vectors that break VC 2.0 itself (a
tampered value, the context order, a subject id that is not a URI). The other
`invalid/` vectors carry valid signatures and break only a v1 profile rule
(such as the value's canonical form), which a generic VC verifier does not
check; the test lists each one as a trust-only rule with its reason.

## 11. Versioning

v1 is frozen: the context bytes, the profile and the canonical forms will not
change. Additive changes that old verifiers would reject (new credential
members, non-string `extra` values) need a new context URL and a new
version. Planned candidates, informed by the
[standards review](research/2026-10-standards.md): `validUntil` for expiring
ratings, incremental (paged) feeds, and a converter to DIF Trust
Establishment.

Securing the same v1 credential as `application/vc+jwt` (VC-JOSE-COSE) is
not a format change: the JWT payload is exactly the unsecured credential of
§4, held to the same profile ([docs/formats/vc-jwt.md](formats/vc-jwt.md)).
Conversions to other formats (RFC 7071 reputons, CAIP-261, `i,j,v` CSV, AT
Protocol and Nostr labels, schema.org) live in [docs/formats/](formats/) and
do not change the v1 format either.

## Appendix: history

- **2015–2017:** the [original protocol README](protocol/README.md) and the [`TrustClaim` JSON-LD](../schema/legacy-2017)
  context (`trustgraph-schema`). Values in `0..1`, `Qm…` IDs.
- **2026, pre-v1** ([PR #11](https://github.com/trustgraph/trustgraph/commit/ab62914142c0336938aaa7595c06ccaa56f3a5b8)):
  W3C VC 2.0 with `eddsa-jcs-2022`, values in `-1..=1`, `Qm…` IDs, the
  `https://trustgraph.net/ns/v1` context URL (not yet published).
- **2026, pre-v1 feeds** ([PR #21](https://github.com/trustgraph/trustgraph/commit/b7dabf46cbfe62385751b8f1a13f4766d614b6a6)):
  a `TrustFeedIndex` document with `owner`, `updated` and a `Qm…` digest.
- **v1** (this document): CIDv1 IDs, the published context and vocabulary,
  the strict credential profile, `replaces`, feed credentials, JSON Schemas
  and test vectors.
  Pre-v1 credentials verify under v1 unless they lack `validFrom`, use a
  non-URI target, or carry non-canonical values.
