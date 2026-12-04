# Decentralized Trust / Verifiable Credentials Ecosystem (late 2026): What the `trust` Rust CLI Should Integrate

Research date: 2026-12-02. Crate data is pulled live from the crates.io API and GitHub API on that date. "upd" is the crates.io `updated_at` field, which tracks the latest publish.

## 1. Status of W3C VC 2.0 family, Data Integrity cryptosuites, JOSE/COSE, SD-JWT, status lists, render method, DID Core 1.1, DID methods, DID Resolution

### Takeaway
The core VC stack Trust Graph already uses is a full W3C Recommendation as of May 2025: VCDM 2.0, Data Integrity 1.0, EdDSA cryptosuites (which include eddsa-jcs-2022), Controlled Identifiers and Bitstring Status List. So Trust Atoms already stand on a final standard. Still moving: DID Core 1.1 and DID Resolution (both CR), BBS (CR, targeted April 2027), Render Method and Confidence Method (WD), VCDM 2.1 (WD), and SD-JWT VC (I-D). SD-JWT itself is now RFC 9901. did:webvh v1.0 is DIF-ratified and DIF/ToIP-"Recommended", and it mandates eddsa-jcs-2022, which is exactly Trust Graph's suite.

### Cited Findings
**W3C VC family (all Recommendations, 15 May 2025)**
- Seven specs became W3C Recommendations together on 15 May 2025: VC Data Model v2.0, VC Data Integrity 1.0, Data Integrity EdDSA Cryptosuites v1.0, Data Integrity ECDSA Cryptosuites v1.0, Securing VCs using JOSE and COSE, Controlled Identifiers v1.0, Bitstring Status List v1.0 — [W3C news](https://www.w3.org/news/2025/the-verifiable-credentials-2-0-family-of-specifications-is-now-a-w3c-recommendation)
- The EdDSA Cryptosuites v1.0 Rec covers eddsa-rdfc-2022 and eddsa-jcs-2022. The ECDSA Rec covers ecdsa-rdfc-2019, ecdsa-jcs-2019 and ecdsa-sd-2023 (selective disclosure) — [W3C news](https://www.w3.org/news/2025/the-verifiable-credentials-2-0-family-of-specifications-is-now-a-w3c-recommendation) (the suite names inside each Rec come from the spec contents; the news post names only the specs)
- Bitstring Status List: the default list has 131,072 entries (~16 KB uncompressed, a few hundred bytes compressed when there are few revocations). It replaces StatusList2021 — [summary of W3C spec via search](https://www.w3.org/TR/vc-bitstring-status-list/)
- VCDM says the issuer URL SHOULD dereference to a controlled identifier document. Data Integrity depends on Controlled Identifiers — [VC Overview Note, June 2026](https://www.w3.org/TR/2026/NOTE-vc-overview-20260618/)
- The VC Overview v1.1 Draft Note is dated 30 July 2026 — [W3C](https://www.w3.org/TR/2026/DNOTE-vc-overview-1.1-20260730/)
- **VC Data Model v2.1** is a Working Draft (22 Oct 2026). It reserves `confidenceMethod` as an extension point — [W3C TR vc-data-model-2.1](https://www.w3.org/TR/vc-data-model-2.1/)
- **BBS (bbs-2023)**, "Data Integrity BBS Cryptosuites v1.0": still a Candidate Recommendation Draft, with drafts on 7 Apr 2026 and 2 Sep 2026 (the WG page says 10 Sep 2026). The latest CR Snapshot is 4 Apr 2024. The 2026 charter expects completion 2027-04-01 (it slipped from 2025-02-28). Digital Bazaar, SpruceID and Trential pass the issuer tests — [W3C history](https://www.w3.org/standards/history/vc-di-bbs/), [WG charter 2026](https://w3c.github.io/vc-charter-2026/), [BBS interop report](https://w3c.github.io/vc-di-bbs-test-suite/)
- **VC Render Method** ("Verifiable Credential Rendering Methods v1.0"): Working Draft 13 Oct 2026. It missed its charter target of Rec in Sept 2026. A Threat Model Draft Note came out 8 Oct 2026 — [W3C TR](https://www.w3.org/TR/vc-render-method/), [charter](https://w3c.github.io/vc-charter-2026/)
- **VC Confidence Methods v1.0** (editors Joe Andrieu, Denken Chen): FPWD 30 Oct 2025, with many WDs through 10 Sep / 22 Oct 2026. It defines `confidenceMethod` in credentialSubject so a verifier can raise confidence that a presenter is the subject — [W3C history](https://www.w3.org/standards/history/vc-confidence-method/), [TR](https://www.w3.org/TR/vc-confidence-method)
- **DID v1.1**: CR Snapshot 5 Mar 2026. It passed its earliest Rec date (5 Apr 2026) without advancing and was still CR as of Oct 2026. Changes: resolution split out into its own spec, the core rebased on Controlled Identifiers v1.0, a single `application/did` media type, and a v1.1 JSON-LD context. Exit criteria depend on DID Resolution — [W3C news](https://www.w3.org/news/2026/w3c-invites-implementations-of-decentralized-identifiers-dids-v1-1/), [TR did-1.1](https://www.w3.org/TR/did-1.1/), [Boston Identity analysis](https://insights.bostonidentity.com/research/w3c-2026-03-05-did-v1-1-candidate-recommendation)
- **DID Resolution v1**: CR Snapshot 6 Aug 2026 (comments closed 3 Sep 2026). DID URL dereferencing is "at risk". A secondary source does not expect Rec before Q1 2027 — [W3C news](https://www.w3.org/news/2026/w3c-invites-implementations-of-decentralized-identifier-resolution-did-resolution-v1/), [ppc.land](https://ppc.land/w3c-sets-september-3-deadline-for-feedback-on-did-resolution-v1/)
- **did:webvh** (formerly did:tdw) v1.0 is a "DIF Ratified Specification". v1.0 allows only SHA-256 plus **eddsa-jcs-2022**, with method value `did:webvh:1.0`. The editor's draft has moved on toward a new version — [DIF spec v1.0](https://identity.foundation/didwebvh/v1.0/), [DIF specs registry](https://github.com/decentralized-identity/specs/blob/main/README.md)
- DIF and ToIP announced did:webvh and did:webplus as the first two "Recommended DID Methods" (June 2026). The did:webvh findings record 8 implementations tested in the W3C DID test suite, with W3C as the standardization target — [DIF blog](https://blog.identity.foundation/two-recommended-did-methods/), [findings](https://github.com/decentralized-identity/did-methods/blob/main/dif-recommended/findings-did-webvh.md)
- **SD-JWT** was published as **RFC 9901** (Proposed Standard). The last draft was -22, May 2025 — [IETF datatracker](https://datatracker.ietf.org/doc/draft-ietf-oauth-selective-disclosure-jwt/22/)
- **SD-JWT VC** is still an Internet-Draft: draft-ietf-oauth-sd-jwt-vc-27 (Nov 2026), now titled "SD-JWT-based Verifiable *Digital* Credentials". It uses RFC 9901 §4 compact format, defines Type Metadata, and uses draft-ietf-oauth-status-list (Token Status List) for status — [datatracker](https://datatracker.ietf.org/doc/draft-ietf-oauth-sd-jwt-vc/)
- AT Protocol uses did:plc and did:web for accounts. Labels carry `src` = DID of the labeler — [Bluesky docs](https://docs.bsky.app/docs/advanced-guides/moderation)

### Inferences
- Trust Graph's choice of VCDM 2.0 + eddsa-jcs-2022 + did:key is fully standards-track (Recommendation). This is a strong "plays nice" story: no need to switch to RDFC (JSON-LD canonicalization), which would pull in heavy JSON-LD/RDF machinery.
- did:webvh is the natural upgrade path for key rotation and HTTPS-published identities, because it uses the same cryptosuite (eddsa-jcs-2022) Trust Graph already implements. Its log is literally a chain of Data Integrity proofs. It solves the roadmap items "key rotation" and "publishing over HTTPS" with a ratified spec.
- Bitstring Status List (Rec) is the standards answer to the "revocation" roadmap item for VCs. For a *reputation* system, though, "supersede with a new atom" (value 0 or a newer statement) plus a signed revocation event in the feed may matter more. Supporting both is cheap.
- BBS, Render Method, Confidence Method and VCDM 2.1 are not final. Don't build on them yet, except perhaps an optional `renderMethod` hint later.
- DID Core 1.1 is CR but stable enough. Emit `@context` / document shapes compatible with Controlled Identifiers v1.0, since did:key and did:webvh docs already follow it.

### Gaps
- Exact RFC 9901 publication date was not found in the results (likely late 2025).
- Did not verify the current status of the IETF Token Status List draft (draft-ietf-oauth-status-list) or whether it became an RFC.
- Statuses of did:peer (DIF), did:jwk, did:dht (TBD/Block → DIF?), and did:plc spec governance were not re-verified for 2026. did:key remains a W3C CCG draft (not re-verified).

## 2. Trust over IP stack, TSP, TRQP, KERI/ACDC/CESR, vLEI, governance frameworks, and ToIP within LF Decentralized Trust

### Takeaway
ToIP now lives inside LF Decentralized Trust (LFDT). It shipped **TSP 1.0** (approved 30 Oct 2026; Rust reference SDK) and **TRQP v2.0** (public review, then apparently approved 2026). The **KERI, ACDC and CESR v1.0** specs were ratified by ToIP on 21 Jan 2026, so they stayed at ToIP rather than moving to DIF. For an agent-to-agent trust-ratings CLI, TSP and TRQP are the two ToIP pieces worth watching and possibly integrating. KERI/ACDC is a parallel universe with a different encoding (CESR) and an EUPL-licensed Rust stack, which makes it expensive to bridge.

### Cited Findings
- **TSP 1.0** was formally approved by the ToIP Technology Stack WG on **30 Oct 2026**. Timeline: Rev 2 in May 2025, Rev 3 began July 2026, finalized as 1.0 in Oct 2026. TSP is "authenticated, confidential and metadata-private messaging between verifiable identifiers" and builds on CESR encoding. The blog is titled "TSP 1.0: A Trust Layer for the Age of AI Agents" (Wenjing Chu, 4 Nov 2026) — [LFDT blog](https://www.lfdecentralizedtrust.org/blog/tsp-1.0-a-trust-layer-for-the-age-of-ai-agents)
- The TSP reference implementation is a Rust SDK at OpenWallet Foundation Labs ("soon part of LF Decentralized Trust"), with Python/JS bindings, CLI test tools and an online testbed — [LFDT blog](https://www.lfdecentralizedtrust.org/blog/tsp-1.0-a-trust-layer-for-the-age-of-ai-agents); the Affinidi page still says "Rev 3 Implementor's Draft" and is out of date — [Affinidi](https://www.affinidi.com/tech/trust-spanning-protocol)
- TSP Rev2 slides were presented at the ToIP 5th Anniversary Symposium, 19–20 Nov 2025 — [LFDT PDF](https://www.lfdecentralizedtrust.org/hubfs/TSP_%20Trust%20Spanning%20Protocol%20(Rev2).pdf?hsLang=en)
- **TRQP** is a read-only "DNS for trust" query protocol for authoritative trust registries. v2.0 separates the governing-authority and registry-operator roles, splits core from bindings (REST/HTTPS first), and adds error handling — [LFDT blog: TRQP v2.0 public review](https://www.lfdecentralizedtrust.org/blog/trust-registry-query-protocol-trqp-v2.0-now-open-for-public-review)
- A 2026 arXiv paper cites "ToIP TRQP specification v2.0, ToIP Approved Deliverable, 2026, DOI 10.5281/zenodo.18789010". This suggests approval, but no direct ToIP announcement was found — [arXiv 2607.10747](https://arxiv.org/pdf/2607.10747)
- ToIP's own model of the "decentralized trust graph": agents perform trust tasks over DIDComm or TSP, and VTC membership in a VTN is verified via TRQP in a trust registry network such as the **Ayra Trust Network** — [arXiv 2607.10747 / search summary](https://arxiv.org/pdf/2607.10747)
- The first Implementers Drafts of TSP and TRQP came out in April 2024. ToIP then moved under LFDT — [LFDT progress report](https://www.lfdecentralizedtrust.org/blog/decentralized-trust-infrastructure-at-lf-a-progress-report)
- **KERI, ACDC, CESR v1.0** were approved by the ToIP Steering Committee on **21 Jan 2026**. There is also a related Dossier spec (trustoverip.github.io/kswg-dossier-specification) — [LFDT blog "A Day in your Life with KERI"](https://www.lfdecentralizedtrust.org/blog/a-day-in-your-life-with-keri), [KERI Suite WG](https://lf-toip.atlassian.net/wiki/spaces/HOME/pages/56819755/KERI+Suite+Working+Group) (the Confluence page still says "Implementers Draft", which is stale)
- The KERI Foundation is pursuing IETF standardization after GDC26 (Sept 2026). The vLEI/KERI suite was discussed at GDC26 — [KERI Foundation](https://keri.foundation/latest-news/gdc26-day-3-vlei-and-kerisuite-misconceptions/)
- keripy (Python) 1.1.17 is listed as the stable reference implementation — [WebOfTrust/keri](https://github.com/WebOfTrust/keri)
- LFDT continues to absorb projects (e.g., IBC joined 9 Nov 2026) — [LFDT blog index](https://www.lfdecentralizedtrust.org/blog)
- The First Person Project White Paper v1.0 (Sept 2025) builds personhood credentials and trust graphs on ToIP/TSP concepts — [FPP white paper](https://static1.squarespace.com/static/6834ee7c55c6376908871a6d/t/68cc3a8c99a9e21f398ea782/1758214796847/The+First+Person+Project+White+Paper+V1.0.pdf)

### Inferences
- TSP is explicitly marketed as a trust layer for AI agents and has a Rust SDK (`tsp_sdk`). That makes it the most on-mission ToIP piece for an "agent-centric trust" CLI. But it is a messaging protocol, not a claims format. Its value to `trust` is as a *transport* for pushing or pulling atoms between agents (an alternative to HTTPS feeds). Medium priority: an optional feature behind a cargo flag.
- TRQP is a thin REST binding. `trust` could (a) *query* a TRQP registry as an input signal to the Agent Lens (e.g., "is this DID an authorized issuer in ecosystem X?"), and (b) *expose* a TRQP-compatible read endpoint over a user's rollups. That gives Trust Graph a formal ToIP interop point at low cost.
- KERI/ACDC/vLEI: the ratified status makes it legitimate, but bridging needs CESR, KELs, witnesses and the EUPL-1.2 Rust stack. For agent trust ratings, the payoff is low unless a target user base is vLEI/GLEIF organizations. Recommendation: skip, but consider resolving `did:webs` (KERI-backed did:web) later via a universal resolver.
- Governance frameworks (ToIP GF metamodel) map naturally onto Trust Graph's "content"/topic dimension. One could publish a Trust Graph governance doc, but this is documentation, not code.

### Gaps
- vLEI-specific 2026 status (GLEIF adoption numbers, spec versions) was not researched in detail.
- Could not confirm whether ToIP is formally renamed or remains a "ToIP" brand inside LFDT. Sources use "Trust Over IP" under the LFDT umbrella.
- No direct confirmation of the TRQP v2.0 approval date.

## 3. Exchange protocols: OpenID4VCI, OpenID4VP, HAIP, DIDComm v2, EUDI Wallet ARF (SD-JWT VC, mdoc). Relevant for a CLI?

### Takeaway
OpenID4VP 1.0 (Jul 2025), OpenID4VCI 1.0 (Sep 2025) and HAIP 1.0 (Dec 2025) are all OIDF Final. But HAIP/EUDI mandates SD-JWT VC or mdoc, X.509 trust, DCQL and FAPI 2.0, which is wallet/enterprise plumbing poorly matched to peer-to-peer trust atoms. DIDComm v2's Rust ecosystem has shifted to Affinidi (sicpa's didcomm-rust is dormant). For the `trust` CLI these are low priority. At most, offer an export-only path that wraps an atom as an SD-JWT VC, or accept an OpenID4VP presentation as evidence later.

### Cited Findings
- OIDF Final dates: OpenID4VP 1.0 on 9 Jul 2025, OpenID4VCI 1.0 on 16 Sep 2025, HAIP 1.0 on 24 Dec 2025 (vote 87/1/19) — [OIDF HAIP announcement](https://openid.net/openid4vc-high-assurance-interoperability-profile-haip-1-0-final-specification-approved/), [mhrsntrk](https://mhrsntrk.com/blog/open-id-for-verifiable-credential-issuance-oidc-4-vci-1-0-is-here)
- HAIP 1.0 requires SD-JWT VC and/or ISO 18013-5 mdoc, DCQL (not Presentation Exchange), FAPI 2.0 controls (DPoP, PKCE), and X.509 certs for issuer/verifier trust — [OIDF](https://openid.net/openid4vc-high-assurance-interoperability-profile-haip-1-0-final-specification-approved/), [walt.id docs](https://docs.walt.id/concepts/data-exchange-protocols/haip)
- OpenID4VP + HAIP had a 98% pass rate at the Nov 2025 interop. Conformance tests are open for self-certification (Aug 2026) — [Hopae](https://www.hopae.com/blog/openid4vc-and-haip-turning-interoperability-from-hope-into-verification)
- The EUDI standards repo tracks HAIP — [EUDI GitHub issue #4](https://github.com/eu-digital-identity-wallet/eudi-doc-standards-and-technical-specifications/issues/4)
- DIDComm/TSP are both cited as the DID-to-DID protocols for trust tasks in the ToIP model — [arXiv 2607.10747](https://arxiv.org/pdf/2607.10747)
- Rust: `didcomm` (sicpa-dlab) 0.4.1, last publish 2023-05-01, repo last pushed 2024-08-14, 34 stars. `affinidi-messaging-didcomm` 0.17.0 published 2026-12-02 with ~137k recent downloads — crates.io API, GitHub API (queried 2026-12-02)
- Rust: impierce `oid4vci` 0.10.0 / `oid4vp` 0.11.0 / `siopv2` 0.9.0 / `oid4vc-core` 0.9.0, all published 2026-11-26 with ~1.1k recent downloads each, Apache-2.0 — crates.io API

### Inferences
- A CLI that issues peer ratings has no natural "issuer server" or "wallet" role, so OpenID4VCI/VP would mean running HTTP servers with OAuth flows. That is overkill. Skip as core features.
- A possible niche feature: `trust export --format sd-jwt-vc` wraps an atom as an SD-JWT VC (RFC 9901), letting atoms be held in EUDI-style wallets. Value is speculative. Defer.
- DIDComm v2 vs TSP: if one agent messaging transport is added, pick TSP. It has ToIP 1.0 status, AI-agent framing, a maintained Rust SDK by the spec authors, and a dual MIT/Apache license. If DIDComm is needed for Aries/ACA-Py-style interop, use the Affinidi crates, not sicpa.

### Gaps
- EUDI ARF current version (2026) and whether it references W3C VCDM Data Integrity at all was not re-verified.
- Did not verify the impierce openid4vc crates' spec-version alignment with the 1.0 Finals.

## 4. Reputation/claims-specific ecosystems: Linked Claims, Open Badges 3.0, Reputons, AT Protocol labelers, Nostr WoT, Ceramic, C2PA, EigenTrust/OpenRank

### Takeaway
The closest conceptual siblings to Trust Atoms are: **LinkedClaims** (DIF Labs draft by Golda Velez: addressable, signed claims about addressable subjects, which can be VCs and now also flow on ATProto); **Nostr NIP-85 Trusted Assertions** (draft; WoT scores 0–100 as kind 30382 events; supported by Amethyst since Mar 2026); and **AT Protocol labels** (signed, DID-sourced metadata on any URI/DID, with a websocket stream). Interop with all three is cheap and high-signal. IETF Reputons (RFC 7071, 2013) is a stable but dormant format, good as a simple export. C2PA is relevant only if atoms target media content.

### Cited Findings
- **LinkedClaims**: a DIF Labs Draft (editors Golda Velez, Andor Kesselman; authors Velez, Agnes Koinange, Phil Long). Requirements: each claim is addressable (has a URI), is about an addressable subject, and is cryptographically signed. A claim MAY be a W3C VC. It defines "LinkedClaim profiles" for conformance — [DIF Labs spec](https://identity.foundation/labs-linkedclaims/), [GitHub](https://github.com/decentralized-identity/labs-linkedclaims)
- The companion paper "Addressability as the Missing Link (In the Web of Trust)" is in the repo. The RWOT11 (2023) paper "Composing Credentials via LinkedClaims and Cryptographic Binding" — [GitHub](https://github.com/decentralized-identity/labs-linkedclaims), [Google Scholar](https://scholar.google.com/citations?user=z29hoscAAAAJ&hl=en)
- linkedclaims.com runs LinkedClaims on the AT Protocol. Claims can be about websites, DIDs, credentials or other claims, and each has a stable `claimUri`. LinkedTrust offers an SDK — [linkedclaims.com](https://linkedclaims.com/), [linkedtrust.us](https://linkedtrust.us/linkedclaims/)
- **Nostr NIP-85 Trusted Assertions**: addressable events whose `d` tag = subject. Kinds 30382 (pubkeys), 30383 (events), 30384 (addressable events), 30385 (NIP-73 identifiers). Kind 10040 declares a user's preferred providers. `rank` is a normalized 0–100 score. The spec standardizes outputs, not algorithms — [NIP-85](https://github.com/nostr-protocol/nips/blob/master/85.md), [Nostr Compass](https://nostrcompass.org/en/topics/nip-85/)
- Amethyst v1.06.0 (Mar 2026) publishes and consumes NIP-85. Providers include Brainstorm/Grapevine (GrapeRank, PageRank), wot-scoring (Go) and nostr-veil (LSAG ring-signature privacy WoT) — [Nostr Compass](https://nostrcompass.org/en/topics/nip-85/), [nostr-veil](https://github.com/forgesworn/nostr-veil), [wot-scoring](https://pkg.go.dev/github.com/joelklabo/wot-scoring)
- **AT Protocol labels**: v1 signed protocol objects with fields `src` (labeler DID), `uri`, optional `cid`, `val`, optional `neg`, `cts`, `ver`, `sig`. Distributed via `com.atproto.label.subscribeLabels` websocket and optionally `queryLabels`. Clients pick labelers via the `atproto-accept-labelers` header. Labels are not stored in repos — [atproto label spec](https://atproto.com/specs/label), [Bluesky moderation docs](https://docs.bsky.app/docs/advanced-guides/moderation), [Discussion #4611](https://github.com/bluesky-social/atproto/discussions/4611)
- Proposal 0016 ("Atproto Spaces") adds `com.atproto.label.record` for unsigned labels on non-public data — [proposal](https://github.com/bluesky-social/proposals/blob/main/0016-permissioned-data/README.md)
- **IETF Reputons**: RFC 7071, "A Media Type for Reputation Interchange" (Nov 2013, Proposed Standard). It defines the application/reputon+json media type with rater, assertion, rated, rating, sample-size and generated/expires fields — [RFC 7071](https://www.rfc-editor.org/rfc/rfc7071)
- **C2PA**: the Rust `c2pa` crate 0.92.4, published 2026-12-02, ~1.12M recent downloads, MIT OR Apache-2.0 — crates.io API
- **OpenRank** (Karma3 Labs): `openrank-sdk` 0.2.2, last publish 2025-08-21, 16 recent downloads (repo openrank-tee) — crates.io API

### Inferences
- LinkedClaims is the most philosophically aligned spec. Making every Trust Atom satisfy its three requirements (URI-addressable atom via multihash, addressable subject/target, signed) and declaring a "Trust Graph LinkedClaim profile" is close to free. It is a concrete "play nice with Golda's ecosystem" deliverable. Mapping: atom `source`→claim issuer, `target`→subject, `content`→claim/aspect, `value`→score/confidence.
- NIP-85 is the most deployed WoT-score exchange format in 2026. A `trust export --format nip85` (publishing Agent Lens rollups as kind 30382/30385 events, signed with a separate secp256k1 key as the spec suggests per algorithm) and `trust import --from nostr` would put Trust Graph scores into live clients. The mature `nostr`/`nostr-sdk` crates (MIT) make it moderate effort. Note: Nostr uses secp256k1 Schnorr keys, not Ed25519, so a key-bridging statement (did:key Ed25519 ↔ npub) is needed. This could itself be a Trust Atom or a VC.
- AT Protocol labels are shaped almost exactly like Trust Atoms without the numeric value (`src`, `uri`, `val`, `neg`). Running a labeler (subscribeLabels websocket) is server work. An import path (subscribe to labelers and convert labels to atoms with fixed values, e.g., `!hide`→-1) is cheap via `atrium-api` / `bsky-sdk` (MIT) or `jacquard` (MPL-2.0). Export as a labeler is a later server project.
- Reputons are a trivial JSON mapping (already on the roadmap). Do it, but expect little real-world consumption.
- EigenTrust/OpenRank: no healthy Rust library to depend on. Implement EigenTrust-like or personalized PageRank directly inside Agent Lens (the algorithms are small), and cite the papers.

### Gaps
- Open Badges 3.0 / CLR 2.0 (1EdTech): status and adoption were not re-verified in this pass. From prior knowledge, OB 3.0 is a VCDM-based (originally 1.1, moving to 2.0) final 1EdTech spec. Low relevance except as an import source of "achievement" claims.
- Ceramic (ComposeDB) 2026 status was not researched. Prior signals suggested pivoting and declining relevance.
- NIP-32 (labeling, kind 1985) was not separately verified. It is a general-purpose label NIP and complements NIP-85.
- No authoritative source found on "Verifiable Trust" as a named spec distinct from the above.

## 5. Rust crates: maturity, license, maintenance (data from crates.io/GitHub APIs, 2026-12-02)

### Takeaway
The healthy Rust picks are: spruceid `ssi` family (Apache-2.0, very active), `didwebvh-rs` (DIF, published today, high downloads), `affinidi-tdk-rs` family (DIDComm, did:peer, resolver cache; active), `tsp_sdk` (OWF Labs, 0.16 Oct 2026), `josekit`, `coset`, `multibase`/`multihash`, `serde_jcs`, `nostr-sdk`, `atrium-api`, `c2pa`, `zkryptium` (BBS). Stale or risky: `didcomm` (sicpa; 2023), `sd-jwt-rs` (OWF Labs; last publish Oct 2024 despite a 2026 repo push), `identity_iota` (last stable 1.5.1 Apr 2025, repo moved), `cesride`/`keride` (WebOfTrust, 2023–24), `did-key` (DIF did-key.rs, 2022), `didkit` (2023), `openrank-sdk`. KERI in Rust = THCLab `keri-core`/`cesrox`, active but **EUPL-1.2** (weak copyleft). Key finding: **`ssi` does not implement eddsa-jcs-2022.** Its suites include eddsa-rdfc-2022, eddsa-2022, ecdsa-rdfc-2019, ecdsa-sd-2023 and bbs-2023, but no JCS suites. Trust Graph's own JCS implementation therefore remains necessary.

### Cited Findings
Crate table (crates.io API, queried 2026-12-02; version | last publish | total dl | recent 90-day dl | license):
- `ssi` 0.16.0 | 2026-04-16 | 220k | 32k | Apache-2.0 (spruceid/ssi, repo pushed 2026-11-10, 266 stars) — [crates.io](https://crates.io/crates/ssi), [GitHub](https://github.com/spruceid/ssi)
- `ssi-vc` 0.9.2 (2026-06-30); `ssi-data-integrity` 0.4.0, `ssi-sd-jwt` 0.6.0, `ssi-jws` 0.5.0, `ssi-claims` 0.7.0, `ssi-dids` 0.5.0, `did-method-key` 0.5.0, `did-jwk` 0.4.0, `did-pkh` 0.5.0 (all 2026-02-13); `did-web` 0.5.1 (2026-06-02); `ssi-status` 0.8.1 (2026-06-02); `ssi-cose` 0.2.0 (2026-02-03) — all Apache-2.0 — [crates.io](https://crates.io/crates/ssi)
- `ssi-status` 0.8.1 source contains `bitstring_status_list`, `bitstring_status_list_20240406` and `token_status_list` modules plus an HTTP client with cache — inspected crate source from [static.crates.io](https://crates.io/crates/ssi-status)
- `ssi-data-integrity-suites` 0.4.0 W3C suites present in source: `bbs_2023`, `ecdsa_rdfc_2019`, `ecdsa_sd_2023`, `eddsa_2022`, `eddsa_rdfc_2022`, `ed25519_signature_2018/2020`, `json_web_signature_2020`, plus legacy. **No `eddsa-jcs-2022` / `ecdsa-jcs-2019`** — inspected crate source from [crates.io](https://crates.io/crates/ssi-data-integrity-suites)
- The ssi README advertises VCDM 1.1 and 2.0, Data Integrity, JWT-VC, and a v1.66 Rust badge. The only listed audit is Trail of Bits, 14 Mar 2022 — [GitHub README](https://github.com/spruceid/ssi)
- `didwebvh-rs` 0.8.5 | 2026-12-02 | 195k | 121k | Apache-2.0 (decentralized-identity/didwebvh-rs, pushed 2026-12-02). Older `did-webvh` (Affinidi) 0.1.8 last published 2025-08 — [crates.io](https://crates.io/crates/didwebvh-rs)
- `affinidi-tdk` 0.53.0, `affinidi-messaging-didcomm` 0.17.0, `affinidi-did-resolver-cache-sdk` 0.10.0 (all 2026-12-02); `did-peer` 0.7.5 (2025-11-03) — Apache-2.0 — [GitHub affinidi-tdk-rs](https://github.com/affinidi/affinidi-tdk-rs)
- `tsp_sdk` 0.16.0 | 2026-10-22 | 1.7k | 537 | Apache-2.0 OR MIT (openwallet-foundation-labs/tsp, 72 stars). Note: the `tsp` crate name is an unrelated 2017 tendermint crate — [crates.io](https://crates.io/crates/tsp_sdk), [GitHub](https://github.com/openwallet-foundation-labs/tsp)
- `sd-jwt-rs` 0.7.1 | **2024-10-18** | 90k | 57k | Apache-2.0 OR MIT (repo pushed 2026-11-10 but no release since 2024, which predates RFC 9901). Alternative: `sd-jwt-payload` (IOTA) 0.5.1, 2026-01-14 — [crates.io](https://crates.io/crates/sd-jwt-rs), [crates.io](https://crates.io/crates/sd-jwt-payload)
- `didcomm` (sicpa) 0.4.1 | **2023-05-01** | repo pushed 2024-08-14 — [GitHub](https://github.com/sicpa-dlab/didcomm-rust)
- `identity_iota` / `identity_credential` / `identity_jose` 1.5.1 | **2025-04-16** (max stable). The GitHub repo iotaledger/identity.rs returned "Moved Permanently" — [crates.io](https://crates.io/crates/identity_iota)
- KERI Rust: `keri-core` / `keri-controller` / `teliox` 0.18.0 (2026-12-02, **EUPL-1.2**, THCLab/keriox, 27 stars); `cesrox` 0.1.8 and `said` 0.5.4 (2026-10-21, EUPL-1.2); WebOfTrust `cesride` 0.6.4 (2024-03-06, repo pushed 2024-06), `keride` 0.1.0 (2023), `keriox` crate 0.0.2 (2022) — [crates.io](https://crates.io/crates/keri-core), [GitHub](https://github.com/WebOfTrust/cesride)
- impierce `oid4vci` 0.10.0 / `oid4vp` 0.11.0 / `siopv2` 0.9.0 (2026-11-26, Apache-2.0, 43 stars) — [GitHub](https://github.com/impierce/openid4vc)
- Primitives: `josekit` 0.11.1 (2026-11-28, MIT/Apache, 803k recent); `coset` 0.4.2 (2026-03-02, Apache-2.0, Google); `multibase` 0.9.3 (2026-06-29, MIT); `multihash` 0.19.5 + `multihash-codetable` 0.2.2 (2026-04-27, MIT); `serde_jcs` 0.4.0 (2026-11-22, MIT/Apache, 4.3M recent); `json-canon` 0.1.3 (2023); `ed25519-dalek` 3.0.0 (2026-07-06, BSD-3); `json-ld` 0.23.0 (2026-11-17); `iref` 5.0.0 — [crates.io](https://crates.io)
- BBS: `zkryptium` 0.9.0 (2026-11-26, Apache-2.0, 75k recent); `bbs` (Hyperledger Ursa) 0.4.1, 2020, dead — [crates.io](https://crates.io/crates/zkryptium)
- did:dht: no `did-dht` crate found. `pkarr` 9.0.0 (2026-11-12, MIT), the Mainline-DHT signed-records library underlying did:dht-style publishing, exists. did:plc: no `did_plc` crate found (atrium covers ATProto clients) — crates.io API
- Social: `nostr` 0.45.9 / `nostr-sdk` 0.45.7 (Nov–Dec 2026, MIT, ~1.25M/690k recent); `atrium-api` 0.26.0 / `bsky-sdk` 0.2.0 (2026-10-27, MIT); `jacquard` 0.12.2 (MPL-2.0) — crates.io API
- `didkit` 0.6.0 (2023-06-30) and DIF `did-key` 0.2.1 (2022-11-27) are stale — crates.io API
- trustgraph/trustgraph-rust-cli: Apache-2.0, pushed 2026-11-30, 2 stars — [GitHub API](https://github.com/trustgraph/trustgraph-rust-cli)

### Inferences
- Do **not** replace Trust Graph's signing core with `ssi`. ssi lacks eddsa-jcs-2022 and is a heavy dependency (JSON-LD/RDF stack). Better options: (a) keep the in-house JCS + ed25519-dalek path; (b) consider upstreaming an `eddsa-jcs-2022` suite to spruceid/ssi as ecosystem goodwill; (c) use ssi selectively for **verification of foreign credentials** (eddsa-rdfc-2022, ecdsa, JWT-VC) and **DID resolution** (did:web, did:jwk, did:pkh) behind an optional `interop` cargo feature.
- `didwebvh-rs` is the single highest-value new dependency: maintained by DIF, Apache-2.0, very active, and built on the same cryptosuite.
- For status lists, `ssi-status` already implements Bitstring Status List and Token Status List. Generating a bitstring yourself is ~100 lines (gzip + base64url + multibase 'u'), so prefer implementing it in-house to avoid the ssi dependency weight. Use ssi-status only for verifying others' lists.
- Licensing: everything recommended is Apache-2.0/MIT, compatible with the CLI's Apache-2.0. Avoid EUPL-1.2 (keriox) and MPL-2.0 (jacquard) in the default build, or isolate them behind optional features.
- sd-jwt-rs has not published since RFC 9901. If SD-JWT is ever needed, evaluate `ssi-sd-jwt` or `sd-jwt-payload` first.

### Gaps
- Exact last-release dates for crates are approximated by crates.io `updated_at` (latest publish).
- Did not check whether `didwebvh-rs` brings its own JCS/eddsa implementation that `trust` could reuse, or whether it depends on ssi or affinidi crates.
- Did not check identity.rs's new repo location or whether 1.6+ pre-releases exist.

## 6. Prioritized integration recommendations for the `trust` CLI (commands, effort, value) and what to skip

### Takeaway
Integrate in this order:
1. **did:webvh** (identity, rotation, HTTPS publishing)
2. **Publish the JSON-LD context + LinkedClaims profile + Controlled Identifier docs**
3. **Bitstring Status List + signed revocation atoms**
4. **Export adapters**: Reputons (RFC 7071), Nostr NIP-85, ATProto labels import
5. **DID resolution for foreign identities** (did:web, did:jwk, did:plc, did:webvh, did:peer) via a pluggable resolver
6. **TRQP query/serve**
7. **TSP transport** (optional feature)

Skip OpenID4VCI/VP/HAIP, mdoc, DIDComm (unless demanded), KERI/ACDC/vLEI, BBS (until Rec), and VC-JOSE-COSE/SD-JWT VC as primary formats.

### Cited Findings (basis for the recommendations)
- did:webvh v1.0 mandates eddsa-jcs-2022 + SHA-256 and is DIF Ratified and DIF/ToIP Recommended — [DIF v1.0](https://identity.foundation/didwebvh/v1.0/), [DIF blog](https://blog.identity.foundation/two-recommended-did-methods/)
- `didwebvh-rs` 0.8.5, Apache-2.0, active — [crates.io](https://crates.io/crates/didwebvh-rs)
- Bitstring Status List v1.0 is a W3C Rec — [W3C news](https://www.w3.org/news/2025/the-verifiable-credentials-2-0-family-of-specifications-is-now-a-w3c-recommendation)
- LinkedClaims requires addressable, signed claims about addressable subjects, and allows VCs and profiles — [DIF Labs](https://identity.foundation/labs-linkedclaims/)
- NIP-85 kind 30382 `rank` 0–100, with per-algorithm keys recommended — [NIP-85](https://github.com/nostr-protocol/nips/blob/master/85.md)
- AT labels: `src`/`uri`/`val`/`neg`, signed, `subscribeLabels` — [atproto](https://atproto.com/specs/label)
- TRQP v2.0 has a REST/HTTPS binding and a read-only query model — [LFDT](https://www.lfdecentralizedtrust.org/blog/trust-registry-query-protocol-trqp-v2.0-now-open-for-public-review)
- TSP 1.0 approved 30 Oct 2026, Rust SDK `tsp_sdk` 0.16.0 — [LFDT](https://www.lfdecentralizedtrust.org/blog/tsp-1.0-a-trust-layer-for-the-age-of-ai-agents), [crates.io](https://crates.io/crates/tsp_sdk)
- HAIP requires SD-JWT VC/mdoc, X.509 and FAPI 2.0 — [OIDF](https://openid.net/openid4vc-high-assurance-interoperability-profile-haip-1-0-final-specification-approved/)
- ssi lacks eddsa-jcs-2022 (source inspection) — [crates.io ssi-data-integrity-suites](https://crates.io/crates/ssi-data-integrity-suites)

### Inferences (the opinionated plan)

**Tier 1 — do now (high value, low–medium effort)**
1. **did:webvh identities** — `trust id create --method webvh --domain example.com[/path]`, `trust id rotate`, `trust id publish` (writes `.well-known/did.jsonl` / `did.jsonl` log + `did.json` for did:web compatibility), `trust id resolve <did>`. Dependency: `didwebvh-rs`. Effort: M (1–2 weeks). Value: very high. It solves the key rotation and HTTPS publishing roadmap items with a ratified spec using the same cryptosuite. Keep did:key as the zero-infra default. Allow a did:key to be pre-rotation-linked or `alsoKnownAs`-linked to a webvh DID.
2. **Publish the JSON-LD context at trustgraph.net/ns/v1 + JSON Schema + LinkedClaims profile** — the context must be static, versioned and immutable. Use `credentialSchema` (JsonSchema type) in each atom. Write a one-page "Trust Graph LinkedClaims Profile" mapping atom fields to LinkedClaims, and give every atom a resolvable URI (`https://<feed>/atoms/<multihash>` or a `urn:multihash:` / `hl:` form). Command: `trust schema print`, `trust atom uri <id>`. Effort: S. Value: high (interop credibility with VC tooling and the LinkedTrust ecosystem; contexts are needed even under JCS because VCDM 2.0 requires `@context`).
3. **Revocation via Bitstring Status List + signed retraction** — `trust revoke <atom-id>` both (a) flips a bit in the issuer's `BitstringStatusListCredential` (published alongside the feed) and (b) emits a signed retraction/supersede event. `trust verify` checks `credentialStatus`. Implement generation in-house (gzip + multibase). Optionally use `ssi-status` for verifying third-party lists. Effort: S–M. Value: high (W3C Rec; required for "plays nice").
4. **Signed HTTPS feeds as a VerifiablePresentation or a JSON Lines feed of VCs** — `trust publish`, `trust follow <did|url>`, `trust pull`. Discover the feed URL via a `service` entry (e.g., type `TrustGraphFeed`) in the did:webvh/did:web DID document, which is standard Controlled Identifier / DID Core service-endpoint usage. Effort: M. Value: very high (core roadmap; DID service endpoints make it standards-native).

**Tier 2 — next (medium value, low–medium effort; ecosystem bridges)**
5. **Export/import adapters** — `trust export --format reputon|nip85|atproto-label|linkedclaim`, `trust import --format atproto-labels --labeler <did>`, `trust import --format nip85 --provider <npub>`.
   - Reputons (RFC 7071): S, low-medium value (roadmap; mostly symbolic).
   - NIP-85: M (needs a secp256k1 key plus a signed did:key↔npub link atom; `nostr-sdk`, MIT). Medium-high value: largest live WoT-score consumer base in 2026.
   - ATProto labels import: S–M (`atrium-api`). Map label `val` to `content` and `neg` to retraction.
   - ATProto labeler export (running `subscribeLabels`) is a server, so defer.
6. **Pluggable DID resolution for foreign DIDs** — `trust resolve <did>`. Support did:key, did:web, did:webvh natively, plus did:jwk and did:pkh via `ssi` (optional feature), did:peer via Affinidi `did-peer`, did:plc via an HTTP call to plc.directory (no crate needed), and a `--universal-resolver <url>` fallback for everything else (did:webs, did:dht, did:ion). This matters because atoms may target identities from other ecosystems (Bluesky did:plc, Nostr, KERI did:webs). Effort: M. Value: medium-high.
7. **Verify foreign VCs as evidence** — `trust verify <file>` accepts eddsa-rdfc-2022 / ecdsa / JWT-VC via `ssi` behind a feature flag. This lets Agent Lens weight atoms by verified credentials (e.g., Open Badges 3.0). Effort: M. Value: medium.

**Tier 3 — later / optional features**
8. **TRQP** — `trust registry query --registry <url> --entity <did> --authorization <x>` as an input signal. Optionally `trust serve --trqp` exposes rollups as a read-only TRQP endpoint. Effort: S (client), M (server). Value: medium (the official ToIP interop handle; Ayra network).
9. **TSP transport** — `trust send/recv --transport tsp` via `tsp_sdk` (MIT/Apache) behind a cargo feature. Effort: M–L (CESR, VIDs; pre-1.0 SDK). Value: medium, rising (TSP 1.0 is positioned for AI agents, the core audience).
10. **Upstream `eddsa-jcs-2022` to spruceid/ssi** — goodwill plus test vectors, and lets ssi-based verifiers check Trust Atoms. Effort: M. Value: medium (ecosystem).
11. **Render Method / Confidence Method hints** — wait for Rec (expected 2027).

**Skip (with reasons)**
- OpenID4VCI / OpenID4VP / HAIP / EUDI ARF / mdoc (ISO 18013-5): issuer-wallet-verifier enterprise flows with X.509 + FAPI 2.0. They do not fit peer trust ratings.
- SD-JWT VC and VC-JOSE-COSE as primary formats: they would fork the signing model. Maybe an export later. Selective disclosure isn't a core need for public ratings.
- BBS / ecdsa-sd-2023: still CR (BBS) or unnecessary. Revisit for private or unlinkable ratings in 2027.
- DIDComm v2: superseded in mission-fit by TSP, and sicpa crate is dormant. Use Affinidi only if Aries interop is demanded.
- KERI/ACDC/CESR/vLEI: ratified, but a separate stack with an EUPL Rust implementation and high bridging cost. Resolve did:webs via a universal resolver instead.
- IOTA identity.rs (ledger-bound, last stable Apr 2025); Ceramic; OpenRank SDK (stale). Implement EigenTrust/PPR inside Agent Lens instead.
- JSON-LD/RDFC canonicalization (eddsa-rdfc-2022) for issuance: JCS is a Rec-level suite. Avoid the RDF dependency tree.

### Gaps
- Effort estimates are inferences, not sourced. They assume one experienced Rust dev familiar with the codebase.
- Did not inspect the trustgraph-rust-cli source to confirm current command names or how the feed format is defined.
- The "plays nice" value of NIP-85 vs ATProto depends on target users. No user research was available.
