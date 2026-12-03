---
name: reputation-formats
description: Field-by-field mappings between Trust Graph Trust Atoms (and Agent Lens rollups) and other reputation and claims formats, with lossiness notes, to drive `trust convert --to …` / `trust export --format …` / `trust import` work. Covers IETF Reputons (RFC 7071, application/reputon+json), DIF Labs LinkedClaims and a Trust Graph LinkedClaim profile, Nostr NIP-85 Trusted Assertions (kinds 30382-30385, 10040) and NIP-32 labels (kind 1985), AT Protocol labels (src/uri/val/neg, subscribeLabels), Open Badges 3.0, and EigenTrust / Appleseed / personalized PageRank for the lens. Use when implementing an export or import adapter, a key bridge (did:key to npub), or comparing the Trust Cascade with other trust algorithms.
---

# Reputation formats: Trust Atom mappings

## The Trust Atom (source of truth: `crates/trustgraph-core/src/atom.rs`)

| Field | Type | Notes |
|---|---|---|
| `source` | string, required | usually `did:key:z6Mk…`; no whitespace |
| `target` | string, required | DID, URL or other identifier; ≠ source |
| `content` | string, optional | topic or comma-separated tags; topic match is case-insensitive per tag |
| `value` | decimal **string**, optional | `-1..=1`, 9 significant figures; negative = distrust |
| `timestamp` | RFC 3339, optional | becomes VC `validFrom` |
| `extra` | map string→string, optional | rollups: `rollup=agent-lens`, `depth`, `decay`, `confidence` |

Signed form: VC 2.0 + eddsa-jcs-2022 (`vc-data-integrity` skill). ID: `Qm…`
SHA2-256 multihash of JCS(atom). Rollups are atoms from the lens root's point of
view; `LensEntry.raters`/`hops` are **not** carried into rollup atoms today.

## At a glance

| Format | Status | Natural unit | Signed? | Value scale | Best direction | Effort |
|---|---|---|---|---|---|---|
| **LinkedClaims** | DIF Labs Draft | one claim | yes (MUST) | free (`confidence` in example) | atom ↔ claim, near-lossless | S |
| **Reputons** (RFC 7071) | Proposed Standard, Nov 2013; dormant | one rating, array per application | no | `rating` 0..1 | export | S |
| **NIP-85** | `draft` `optional`; live in Amethyst since Mar 2026 | lens **rollup** per subject | yes, secp256k1 Schnorr, per-algorithm key | `rank` 0–100 | export rollups; import providers | M |
| **NIP-32** | `draft` `optional` | label on event/pubkey/url/topic | yes (Nostr event) | none | export raw atoms as labels | S–M |
| **ATProto labels** | protocol spec, `ver: 1` | label on at:// URI or DID | yes, DRISL-CBOR + SHA-256, `#atproto_label` key | none; numeric scores discouraged | **import**; export later (server) | S–M |
| **Open Badges 3.0** | 1EdTech, VCDM-based (unverified) | achievement credential | yes (VC) | none | import as evidence | M |

## Universal lossiness rules

1. **Signatures don't survive.** Except LinkedClaims (a signed VC can *be* the
   claim), every export drops the eddsa-jcs-2022 proof. Exports must not claim
   authenticity; include the atom ID (`Qm…`) and, where possible, a URL to the
   signed credential so consumers can verify.
2. **Distrust is the usual casualty.** Most formats are 0..1 or label-only. Pick a
   documented rule (rescale, clamp, or separate assertion) per format and test that
   negative values never silently become positive.
3. **`extra` rarely has a home.** Put it in an extension member/tag only when the
   format allows extensions; otherwise drop it and say so in `--help`.
4. **Round-trip guarantee is per format.** State it in the issue: lossless,
   lossless-with-extension, or lossy. Property-test the guaranteed direction.
5. **Imported data is unsigned by Trust Graph.** Imported items become atoms whose
   `source` is the foreign signer's identifier, stored as **unsigned** atoms (the
   store allows them) with provenance in `extra` (e.g. `via`, `orig-id`). Never
   sign foreign claims with the user's key; the user may sign their *own* atom
   saying they trust that provider.

## Command shape (decide in the issue)

The roadmap says `trust convert --to reputon`; the research says
`trust export --format reputon|nip85|atproto-label|linkedclaim`. Suggested split:
pure, per-item, unsigned mappings extend **`trust convert --to`** (reputon,
linkedclaim, unsigned label JSON); anything that needs another key, signing, or
network (NIP-85 events, publishing labels) goes under **`trust export`**; reading
foreign formats is **`trust import --format …`**. Mapping functions are pure and can
live in `trustgraph-core` (exposed via `api`), networking stays in the CLI.

## Lens algorithms (for "compare the cascade with EigenTrust and Appleseed")

No healthy Rust library to depend on (`openrank-sdk` 0.2.2 stale since 2025-08-21).
Implement candidates inside `graph.rs` behind an option and compare on fixtures.
See `references/lens-algorithms.md`.

## References

- `references/reputons.md`: RFC 7071 structure and the atom ↔ reputon table.
- `references/linkedclaims.md`: LinkedClaims requirements and the proposed Trust
  Graph LinkedClaim profile.
- `references/nostr.md`: NIP-85 and NIP-32 mappings, the did:key ↔ npub key bridge.
- `references/atproto-labels.md`: label schema, signing, import mapping.
- `references/open-badges.md`: Open Badges 3.0 as imported evidence (brief).
- `references/lens-algorithms.md`: the Trust Cascade vs EigenTrust, Appleseed,
  personalized PageRank, GrapeRank, and how to run the comparison.
