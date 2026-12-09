# Spec status and Rust crates (as of 2026-12-02)

All data from the factory research notes (`trust_ecosystem.md`), which pulled crate
data live from the crates.io and GitHub APIs on 2026-12-02. "Last publish" is the
crates.io `updated_at` field. Items marked *(unverified)* were gaps in the research.

## W3C

| Spec | Status | Date | URL |
|---|---|---|---|
| VC Data Model v2.0 | Recommendation | 15 May 2025 | https://www.w3.org/TR/vc-data-model-2.0/ |
| VC Data Integrity 1.0 | Recommendation | 15 May 2025 | https://www.w3.org/TR/vc-data-integrity/ |
| Data Integrity EdDSA Cryptosuites v1.0 (eddsa-rdfc-2022, **eddsa-jcs-2022**) | Recommendation | 15 May 2025 | https://www.w3.org/TR/vc-di-eddsa/ |
| Data Integrity ECDSA Cryptosuites v1.0 (ecdsa-rdfc-2019, ecdsa-jcs-2019, ecdsa-sd-2023) | Recommendation | 15 May 2025 | https://www.w3.org/TR/vc-di-ecdsa/ |
| Securing VCs using JOSE and COSE | Recommendation | 15 May 2025 | https://www.w3.org/TR/vc-jose-cose/ |
| Controlled Identifiers v1.0 | Recommendation | 15 May 2025 | https://www.w3.org/TR/cid-1.0/ |
| Bitstring Status List v1.0 | Recommendation | 15 May 2025 | https://www.w3.org/TR/vc-bitstring-status-list/ |
| VC Data Model v2.1 | Working Draft (reserves `confidenceMethod`) | 22 Oct 2026 | https://www.w3.org/TR/vc-data-model-2.1/ |
| Data Integrity BBS Cryptosuites v1.0 | CR Draft (CR Snapshot 4 Apr 2024); completion expected 2027-04-01 | drafts 7 Apr, 2 Sep 2026 | https://www.w3.org/standards/history/vc-di-bbs/ |
| VC Rendering Methods v1.0 | Working Draft (missed Sep 2026 Rec target) | 13 Oct 2026 | https://www.w3.org/TR/vc-render-method/ |
| VC Confidence Methods v1.0 | Working Draft | 22 Oct 2026 | https://www.w3.org/TR/vc-confidence-method |
| DID v1.1 | CR Snapshot (still CR Oct 2026) | 5 Mar 2026 | https://www.w3.org/TR/did-1.1/ |
| DID Resolution v1 | CR Snapshot; DID URL dereferencing "at risk"; Rec not expected before Q1 2027 | 6 Aug 2026 | https://www.w3.org/TR/did-resolution/ |
| VC Overview (Note) | Note; v1.1 Draft Note 30 Jul 2026 | 18 Jun 2026 | https://www.w3.org/TR/2026/NOTE-vc-overview-20260618/ |
| did:key | W3C CCG draft *(unverified for 2026)* | — | https://w3c-ccg.github.io/did-key-spec/ |

## DIF, ToIP / LFDT

| Spec | Status | Date | URL |
|---|---|---|---|
| did:webvh v1.0 (formerly did:tdw) | DIF Ratified; DIF/ToIP "Recommended DID Method" (with did:webplus) | Recommended Jun 2026 | https://identity.foundation/didwebvh/v1.0/ |
| LinkedClaims | DIF Labs Draft | — | https://identity.foundation/labs-linkedclaims/ |
| TSP (Trust Spanning Protocol) 1.0 | Approved by ToIP Technology Stack WG | 30 Oct 2026 | https://www.lfdecentralizedtrust.org/blog/tsp-1.0-a-trust-layer-for-the-age-of-ai-agents |
| TRQP (Trust Registry Query Protocol) v2.0 | Public review; cited as "ToIP Approved Deliverable, 2026" (DOI 10.5281/zenodo.18789010) but no direct announcement found | 2026 | https://www.lfdecentralizedtrust.org/blog/trust-registry-query-protocol-trqp-v2.0-now-open-for-public-review |
| KERI, ACDC, CESR v1.0 | Approved by ToIP Steering Committee | 21 Jan 2026 | https://www.lfdecentralizedtrust.org/blog/a-day-in-your-life-with-keri |
| did:peer, did:jwk, did:dht, did:plc governance | *(unverified for 2026)* | — | — |

## IETF, OIDF, social protocols

| Spec | Status | Date | URL |
|---|---|---|---|
| SD-JWT | RFC 9901 (Proposed Standard); exact date not found | ~late 2025 | https://datatracker.ietf.org/doc/draft-ietf-oauth-selective-disclosure-jwt/ |
| SD-JWT VC ("SD-JWT-based Verifiable Digital Credentials") | Internet-Draft -27 | Nov 2026 | https://datatracker.ietf.org/doc/draft-ietf-oauth-sd-jwt-vc/ |
| Token Status List (draft-ietf-oauth-status-list) | *(unverified)* | — | — |
| RFC 7071 Reputons (`application/reputon+json`) | Proposed Standard | Nov 2013 | https://www.rfc-editor.org/rfc/rfc7071 |
| OpenID4VP 1.0 / OpenID4VCI 1.0 / HAIP 1.0 | OIDF Final | 9 Jul 2025 / 16 Sep 2025 / 24 Dec 2025 | https://openid.net/ |
| Nostr NIP-85 Trusted Assertions | `draft` `optional`; Amethyst v1.06.0 (Mar 2026) publishes and consumes | — | https://github.com/nostr-protocol/nips/blob/master/85.md |
| Nostr NIP-32 Labeling | `draft` `optional` | — | https://github.com/nostr-protocol/nips/blob/master/32.md |
| AT Protocol labels | Protocol spec (label schema `ver: 1`) | — | https://atproto.com/specs/label |
| Open Badges 3.0 (1EdTech) | VCDM-based final 1EdTech spec *(prior knowledge, unverified)* | — | https://www.imsglobal.org/spec/ob/v3p0/ |

## Rust crates

| Crate | Version | Last publish | License | Notes |
|---|---|---|---|---|
| `ssi` | 0.16.0 | 2026-04-16 | Apache-2.0 | 220k total / 32k recent dl; repo pushed 2026-11-10. **No eddsa-jcs-2022 / ecdsa-jcs-2019** in `ssi-data-integrity-suites` 0.4.0. One audit (Trail of Bits, Mar 2022) |
| `ssi-vc` | 0.9.2 | 2026-06-30 | Apache-2.0 | |
| `ssi-data-integrity` / `ssi-sd-jwt` / `ssi-jws` / `ssi-claims` / `ssi-dids` | 0.4.0 / 0.6.0 / 0.5.0 / 0.7.0 / 0.5.0 | 2026-02-13 | Apache-2.0 | |
| `did-method-key` / `did-jwk` / `did-pkh` | 0.5.0 / 0.4.0 / 0.5.0 | 2026-02-13 | Apache-2.0 | spruceid |
| `did-web` | 0.5.1 | 2026-06-02 | Apache-2.0 | spruceid |
| `ssi-status` | 0.8.1 | 2026-06-02 | Apache-2.0 | `bitstring_status_list`, `token_status_list`, HTTP client with cache |
| `didwebvh-rs` | 0.8.5 | 2026-12-02 | Apache-2.0 | DIF; 195k total / 121k recent. Dependency tree not inspected *(gap)* |
| `did-webvh` (Affinidi, older) | 0.1.8 | 2025-08 | — | superseded by `didwebvh-rs` |
| `affinidi-tdk` / `affinidi-messaging-didcomm` / `affinidi-did-resolver-cache-sdk` | 0.53.0 / 0.17.0 / 0.10.0 | 2026-12-02 | Apache-2.0 | active |
| `did-peer` (Affinidi) | 0.7.5 | 2025-11-03 | Apache-2.0 | |
| `tsp_sdk` | 0.16.0 | 2026-10-22 | Apache-2.0 OR MIT | openwallet-foundation-labs/tsp. (`tsp` crate is unrelated) |
| `keri-core` / `keri-controller` / `teliox` | 0.18.0 | 2026-12-02 | **EUPL-1.2** | THCLab/keriox |
| `cesrox` / `said` | 0.1.8 / 0.5.4 | 2026-10-21 | **EUPL-1.2** | |
| `cesride` / `keride` | 0.6.4 / 0.1.0 | 2024-03-06 / 2023 | — | WebOfTrust, stale |
| `didcomm` (sicpa) | 0.4.1 | 2023-05-01 | — | dormant |
| `sd-jwt-rs` | 0.7.1 | 2024-10-18 | Apache-2.0 OR MIT | no release since RFC 9901 |
| `sd-jwt-payload` (IOTA) | 0.5.1 | 2026-01-14 | — | alternative |
| `identity_iota` | 1.5.1 | 2025-04-16 | — | repo moved; skip |
| `oid4vci` / `oid4vp` / `siopv2` (impierce) | 0.10.0 / 0.11.0 / 0.9.0 | 2026-11-26 | Apache-2.0 | skip-listed |
| `josekit` | 0.11.1 | 2026-11-28 | MIT/Apache | |
| `coset` | 0.4.2 | 2026-03-02 | Apache-2.0 | |
| `multibase` | 0.9.3 | 2026-06-29 | MIT | |
| `multihash` / `multihash-codetable` | 0.19.5 / 0.2.2 | 2026-04-27 | MIT | |
| `serde_jcs` | 0.4.0 | 2026-11-22 | MIT/Apache | (trustgraph-core uses `serde_json_canonicalizer` 0.3 instead) |
| `ed25519-dalek` | 3.0.0 | 2026-07-06 | BSD-3 | used by trustgraph-core |
| `json-ld` | 0.23.0 | 2026-11-17 | — | avoid in core |
| `zkryptium` (BBS) | 0.9.0 | 2026-11-26 | Apache-2.0 | for 2027 revisit |
| `pkarr` | 9.0.0 | 2026-11-12 | MIT | did:dht-style publishing; no `did-dht` crate |
| `nostr` / `nostr-sdk` | 0.45.9 / 0.45.7 | Nov–Dec 2026 | MIT | |
| `atrium-api` / `bsky-sdk` | 0.26.0 / 0.2.0 | 2026-10-27 | MIT | |
| `jacquard` | 0.12.2 | — | **MPL-2.0** | optional only |
| `c2pa` | 0.92.4 | 2026-12-02 | MIT OR Apache-2.0 | only if atoms target media |
| `openrank-sdk` | 0.2.2 | 2025-08-21 | — | stale |
| `didkit` / DIF `did-key` | 0.6.0 / 0.2.1 | 2023-06-30 / 2022-11-27 | — | stale |

No `did_plc` crate found (use an HTTP call to plc.directory). No `did-dht` crate found.
