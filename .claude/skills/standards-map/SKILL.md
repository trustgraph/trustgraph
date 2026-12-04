---
name: standards-map
description: Decision map of which trust-ecosystem standards Trust Graph's `trust` CLI integrates, in what order, and which it skips. Use when planning or prioritizing trustgraph-rust-cli work that touches interop or standards (W3C VC 2.0, DIDs, did:webvh, JSON-LD context, JSON Schema, LinkedClaims, Bitstring Status List, revocation, signed feeds, Nostr NIP-85, AT Protocol labels, Reputons RFC 7071, DID resolution, TRQP, TSP, OpenID4VC, HAIP, mdoc, KERI, ACDC, vLEI, DIDComm, BBS, SD-JWT VC), when someone asks "should we support X?", when proposing a new `trust` subcommand for interop, or when a new standard or spec status change needs evaluating.
---

# Trust Graph standards map

Status as of **2026-12-02** (research date). Sources: the factory research notes
(`trust_ecosystem.md`) and the report section "Integrate did:webvh first". Re-check
anything older than ~6 months before relying on it.

## The headline

Trust Graph's signing core already stands on **final W3C standards**: VC Data
Model 2.0, Data Integrity 1.0, the EdDSA cryptosuites (incl. `eddsa-jcs-2022`),
Controlled Identifiers 1.0 and Bitstring Status List 1.0 all became W3C
Recommendations on **15 May 2025**. Do not switch suites, do not adopt RDFC.
Keep the in-house JCS signer: **spruceid `ssi` does not implement
`eddsa-jcs-2022`** (see the `vc-data-integrity` skill).

## Integration order

| # | Standard | Status (Dec 2026) | Proposed `trust` commands | Rust crate | Effort | Verdict |
|---|---|---|---|---|---|---|
| 1 | **did:webvh** | DIF Ratified v1.0; DIF/ToIP "Recommended" (Jun 2026); mandates eddsa-jcs-2022 + SHA-256 | create / rotate / publish / resolve (see naming note) | `didwebvh-rs` 0.8.5, Apache-2.0 | M | **Do now** (headline feature) |
| 2 | **JSON-LD context + JSON Schema + LinkedClaims profile** | LinkedClaims: DIF Labs Draft | `schema print`, `atom uri` | none | S | **Do now, first** (warm-up) |
| 3 | **Bitstring Status List + signed retraction** | W3C Rec (15 May 2025) | `revoke`; `verify` checks `credentialStatus` | in-house (~100 lines); `ssi-status` 0.8.1 only to verify others' lists | S–M | **Do now** |
| 4 | **Signed HTTPS feeds via DID service endpoint** | DID Core / Controlled Identifiers | `publish`, `follow`, `pull` | none | M | **Do now** (roadmap Phase 3) |
| 5 | **Export/import adapters** | NIP-85 draft (live in Amethyst); ATProto labels; RFC 7071 (2013); LinkedClaims | `export`/`convert` to `nip85`, `atproto-label`, `reputon`, `linkedclaim`; `import` | `nostr-sdk` 0.45.7, `atrium-api` 0.26.0 (MIT) | S–M each | **Next** |
| 6 | **Foreign DID resolution** | DID Resolution v1: CR Snapshot 6 Aug 2026 | `resolve <did>` | `ssi` (optional), Affinidi `did-peer` 0.7.5 | M | **Next** |
| 7 | **TRQP v2.0** | ToIP; REST binding; approval likely but unconfirmed | `registry query`; later `serve --trqp` | none | S client / M server | **Later** |
| 8 | **TSP 1.0** | ToIP approved 30 Oct 2026 | `send`/`recv --transport tsp` | `tsp_sdk` 0.16.0, Apache-2.0 OR MIT | M–L | **Later**, cargo feature |

**Build order vs value order.** Point the factory at **#2 first**: small,
additive, easy to verify, so it calibrates the pipeline. Then #1 with the full
verification stack (L0–L5) in place. Ready-to-file drafts: `doc/factory/trust-ecosystem/backlog.md`.

**Command naming note (from the code, not the research).** The research proposes
`trust id create --method webvh`, but `trust id [FILE]` already exists and prints
content IDs (`Qm…`). Identity management lives under `trust key new|list|show|export|import`.
Prefer `trust key new --method webvh --domain …`, `trust key rotate`,
`trust key publish`, and a top-level `trust resolve <did>`. The roadmap also uses
`trust convert --to reputon` where the research says `trust export --format reputon`.
Both are maintainer decisions; raise them in the issue, don't pick silently.

## Skip list (and why)

| Standard | Status | Why skip |
|---|---|---|
| OpenID4VCI / OpenID4VP / HAIP / EUDI ARF / mdoc | OIDF Final (VP 9 Jul 2025, VCI 16 Sep 2025, HAIP 24 Dec 2025) | Issuer-wallet-verifier plumbing: SD-JWT VC or mdoc, X.509, DCQL, FAPI 2.0. A peer-rating CLI has no issuer server or wallet role |
| KERI / ACDC / CESR / vLEI | ToIP ratified 21 Jan 2026 | Separate stack (CESR, KELs, witnesses); Rust impl `keri-core` is **EUPL-1.2**. Resolve `did:webs` via a universal resolver instead |
| DIDComm v2 | — | TSP fits the mission better; sicpa `didcomm` 0.4.1 dormant since 2023. Use Affinidi crates only if Aries interop is demanded |
| BBS (bbs-2023) / ecdsa-sd-2023 | BBS still CR; completion expected 2027-04-01 | Not final; selective disclosure is not a core need for public ratings. Revisit for private ratings in 2027 |
| SD-JWT VC / VC-JOSE-COSE as primary format | SD-JWT is RFC 9901; SD-JWT VC is I-D (-27, Nov 2026) | Would fork the signing model. Maybe an export later |
| Render Method / Confidence Method / VCDM 2.1 | WDs (Oct 2026) | Wait for Rec (2027 at earliest) |
| eddsa-rdfc-2022 for issuance | W3C Rec | Pulls in the JSON-LD/RDF stack; JCS is an equally final suite |
| IOTA identity.rs, Ceramic, OpenRank SDK | stale / ledger-bound | Implement EigenTrust-style algorithms inside the Agent Lens instead |

## Goodwill and spikes

- **Upstream an `eddsa-jcs-2022` suite to spruceid/ssi** (M) so ssi-based verifiers
  can check Trust Atoms.
- **Spike first:** confirm Digital Bazaar's eddsa-jcs-2022 package (last published
  Feb 2025) verifies `trust` output before using it as the L5 oracle.

## Keeping this map current (self-improvement hook)

The map decays. When you meet a standard that is not on it, or a status change
(a CR becomes Rec, a crate goes stale, a license changes):

1. Run the checklist in `references/evaluate-a-standard.md`.
2. **Propose, never silently edit.** Write a learning entry (factory
   `learnings/`, or the retro output of the current run) with the evidence:
   canonical URL, status and date, crate data, and the proposed row change.
3. The outer loop's curator turns accepted learnings into a small delta edit to
   this skill, in its own PR, reviewed by a human.

Never move an item from "Skip" to "Do now" inside a product PR.

## References

- `references/evaluate-a-standard.md`: the checklist and scoring rubric.
- `references/status-and-crates.md`: every spec status, canonical URL and Rust
  crate (version, license, last publish) from the 2026-12-02 research.
- Related skills: `vc-data-integrity`, `did-methods`, `trust-over-ip`,
  `reputation-formats`.
