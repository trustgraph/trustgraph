# AT Protocol labels

https://atproto.com/specs/label ; moderation guide
https://docs.bsky.app/docs/advanced-guides/moderation. Labels are signed metadata
from a labeler DID about any at:// URI or DID. They are shaped almost exactly like
Trust Atoms **without the numeric value**.

## Schema (version 1)

| Field | Type | Required | Notes |
|---|---|---|---|
| `ver` | integer | yes | currently `1` |
| `src` | DID | yes | labeler account |
| `uri` | URI | yes | `at://` record or `did:` account |
| `cid` | CID | no | pins a specific version of the subject |
| `val` | string ≤ 128 bytes | yes | lowercase ASCII + inner dashes recommended; `!` prefix = system labels (`!warn`, `!takedown`, `!suspend`). **Encoding numbers/scores, URLs or structure in values is discouraged** |
| `neg` | boolean | no | `true` negates an earlier label with same `src`,`uri`,`val`; omit when false |
| `cts` | datetime | yes | created-at; not inherently trustworthy |
| `exp` | datetime | no | expiry |
| `sig` | bytes | no* | `$bytes` base64 in JSON; required (with `ver`) when transferred as full objects |

**Signing:** schema fields only (incl. `ver`, excl. `sig`, no `$type`) →
deterministic CBOR (DRISL normalization) → SHA-256 → sign the raw hash. Key = the
`#atproto_label` verification method in the labeler's DID document (may equal
`#atproto`). If `#atproto_label` is missing, the label is invalid: don't try other
keys. The labeler's endpoint is service `#atproto_labeler`, type `AtprotoLabeler`.

**Distribution:** `com.atproto.label.subscribeLabels` (WebSocket, `seq` backfill,
`cursor=0` = full history; negated labels removed, negations kept) and optionally
`com.atproto.label.queryLabels`. Labels are not stored in repos. Clients choose
labelers via the `atproto-accept-labelers` header. Proposal 0016 ("Atproto Spaces")
adds unsigned `com.atproto.label.record` for non-public data.

Label value definitions (`app.bsky.labeler.service`, `labelValueDefinitions`) are
app-level (Bluesky), not in the base label spec: check the Bluesky docs before
relying on them.

## Import: label → atom (do this first; S–M)

| Atom | From | Notes |
|---|---|---|
| `source` | `src` (labeler DID, did:plc or did:web) | — |
| `target` | `uri` (and `cid` in `extra.cid`) | — |
| `content` | `val` | — |
| `value` | per-labeler or per-value mapping, configurable; e.g. `!hide`/`!warn` → `-1`, descriptive labels → no value or a user-chosen constant (research example: `!hide` → −1) | **value is invented by the mapping**; record the rule in `extra.mapping` |
| `timestamp` | `cts` | — |
| `extra` | `via=atproto-label`, `cid`, `exp` | — |
| `neg: true` | emits a retraction/supersede of the earlier imported atom (same source/target/content) | lens prefers the latest per (source, target, content), so a later atom with value 0 or a retraction marker works |
| `exp` past | skip or mark expired | spec: don't hydrate expired labels |

Verify `sig` before import when present (DRISL-CBOR + the labeler's
`#atproto_label` key; assume a non-Ed25519 curve until checked, so not the
eddsa-jcs-2022 path). Imported atoms are stored **unsigned**.

Crates: `atrium-api` 0.26.0 / `bsky-sdk` 0.2.0 (MIT); `jacquard` 0.12.2 is MPL-2.0
(optional feature only). Networking (`subscribeLabels`/`queryLabels`) in the CLI crate.

## Export: atom → label (later; server work)

- Running a labeler means serving `subscribeLabels`: a server role. **Defer.**
- A static, unsigned label JSON via `trust convert --to atproto-label` is possible:
  `src = source` (only meaningful if the source DID is an ATProto labeler),
  `uri = target` (only `at://` or `did:` targets qualify), `val = slug(content)`,
  `neg` for retractions, `cts = timestamp`. **Value is lost** (spec discourages
  numeric values); at most encode the sign as distinct `val`s, which is lossy and a
  design decision.
