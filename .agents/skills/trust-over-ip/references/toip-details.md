# ToIP details, sources and open questions

All facts from the factory research notes (2026-12-02) unless marked.

## TSP (Trust Spanning Protocol)

- Approved 1.0 by the ToIP Technology Stack WG on 30 Oct 2026. Timeline: Rev 2 May
  2025; Rev 3 began July 2026; final 1.0 Oct 2026.
  https://www.lfdecentralizedtrust.org/blog/tsp-1.0-a-trust-layer-for-the-age-of-ai-agents
- Defines authenticated, confidential, metadata-private messaging between
  verifiable identifiers; builds on CESR encoding.
- Reference implementation: Rust SDK at OpenWallet Foundation Labs ("soon part of
  LF Decentralized Trust"), Python/JS bindings, CLI test tools, online testbed.
  https://github.com/openwallet-foundation-labs/tsp
- Crate: `tsp_sdk` 0.16.0, published 2026-10-22, 1.7k total / 537 recent downloads,
  Apache-2.0 OR MIT, 72 stars. **The `tsp` crate name is an unrelated 2017
  tendermint crate**: depend on `tsp_sdk`.
- Affinidi's TSP page still says "Rev 3 Implementor's Draft" (stale).
- Rev 2 slides: ToIP 5th Anniversary Symposium, 19–20 Nov 2025.

Open questions for a TSP spike:
- Which VID types does `tsp_sdk` support, and can a did:key or did:webvh Ed25519 key
  be used as a VID directly, or is a separate key needed?
- Does it require an async runtime (likely; CLI crate only either way)?
- Message size limits for batches of atoms; whether to send NDJSON or a VP.

## TRQP (Trust Registry Query Protocol) v2.0

- Read-only query protocol for authoritative trust registries, "DNS for trust".
- v2.0: separates governing-authority and registry-operator roles; splits core
  from bindings (REST/HTTPS first); adds error handling.
  https://www.lfdecentralizedtrust.org/blog/trust-registry-query-protocol-trqp-v2.0-now-open-for-public-review
- Approval: arXiv 2607.10747 cites "ToIP TRQP specification v2.0, ToIP Approved
  Deliverable, 2026, DOI 10.5281/zenodo.18789010". No direct ToIP announcement found.
  **Treat as likely approved, unconfirmed.**
- Ayra Trust Network is cited as an example trust registry network.

Open questions: exact REST endpoints and query/response schema (not in research;
read the spec); how authorizations are named; whether any public registry exists
to test against.

## KERI / ACDC / CESR / vLEI

- KERI, ACDC, CESR v1.0 approved by the ToIP Steering Committee 21 Jan 2026; they
  stayed at ToIP rather than moving to DIF. Related Dossier spec at
  trustoverip.github.io/kswg-dossier-specification. The KERI Suite WG Confluence
  page still says "Implementers Draft" (stale).
- KERI Foundation pursuing IETF standardization after GDC26 (Sep 2026).
- keripy 1.1.17 is the stable reference implementation (Python).
- Rust: `keri-core`, `keri-controller`, `teliox` 0.18.0 (2026-12-02, EUPL-1.2,
  THCLab/keriox, 27 stars); `cesrox` 0.1.8 and `said` 0.5.4 (2026-10-21, EUPL-1.2);
  WebOfTrust `cesride` 0.6.4 (2024-03-06), `keride` 0.1.0 (2023), `keriox` 0.0.2 (2022).
- vLEI 2026 specifics (GLEIF adoption, spec versions): **not researched**.

## Governance frameworks

- ToIP Governance Framework metamodel maps naturally onto Trust Graph's
  `content`/topic dimension. Output would be a document (e.g. "Trust Graph
  governance framework"), not code.

## Exchange protocols ToIP sits next to (context for "why not")

- OpenID4VP 1.0 (9 Jul 2025), OpenID4VCI 1.0 (16 Sep 2025), HAIP 1.0 (24 Dec 2025,
  vote 87/1/19): OIDF Final. HAIP requires SD-JWT VC and/or ISO 18013-5 mdoc, DCQL,
  FAPI 2.0 (DPoP, PKCE), X.509 issuer/verifier trust. OpenID4VP + HAIP had a 98%
  pass rate at the Nov 2025 interop.
- Possible niche, deferred: `trust export --format sd-jwt-vc` wrapping an atom as
  an SD-JWT VC (RFC 9901) for EUDI-style wallets. Value speculative. If ever
  needed, evaluate `ssi-sd-jwt` or `sd-jwt-payload` before `sd-jwt-rs` (no release
  since 2024).

## Not verified

- ToIP formal naming inside LFDT.
- TRQP v2.0 approval date.
- EUDI ARF 2026 version and whether it references W3C Data Integrity.
- vLEI adoption figures.
