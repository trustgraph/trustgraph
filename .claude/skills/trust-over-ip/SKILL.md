---
name: trust-over-ip
description: Trust over IP (ToIP) under LF Decentralized Trust (LFDT) and how Trust Graph fits it. Covers the ToIP stack, TSP 1.0 Trust Spanning Protocol (approved 2026-10-30, Rust `tsp_sdk`), TRQP v2.0 Trust Registry Query Protocol, KERI / ACDC / CESR (ratified Jan 2026; EUPL-licensed keriox), vLEI, did:webs, governance frameworks, verifiable trust communities, Ayra Trust Network, DIDComm vs TSP. Use when someone asks how Trust Graph relates to ToIP, whether to add TSP transport, `trust registry query`, `trust serve --trqp`, KERI support, agent-to-agent trust messaging, or a Trust Graph governance framework.
---

# Trust over IP and Trust Graph

ToIP now lives inside **LF Decentralized Trust (LFDT)**. Whether it is formally
renamed or stays a "ToIP" brand inside LFDT was not confirmed; sources say "Trust
Over IP" under the LFDT umbrella. LFDT keeps absorbing projects (e.g. IBC joined
9 Nov 2026).

## The pieces, as of 2026-12-02

| Piece | What it is | Status | Rust | Trust Graph verdict |
|---|---|---|---|---|
| **TSP 1.0** | "Authenticated, confidential and metadata-private messaging between verifiable identifiers" (VIDs); CESR encoding | **Approved 30 Oct 2026** by the ToIP Technology Stack WG (Rev 2 May 2025, Rev 3 from Jul 2026) | `tsp_sdk` 0.16.0 (2026-10-22), Apache-2.0 OR MIT, openwallet-foundation-labs/tsp; Python/JS bindings, CLI test tools, online testbed | **Later**: optional transport behind a cargo feature (M–L) |
| **TRQP v2.0** | Read-only "DNS for trust" query to authoritative trust registries; separates governing authority from registry operator; core vs bindings (REST/HTTPS first); error handling | Public review; an arXiv paper cites it as "ToIP Approved Deliverable, 2026" (DOI 10.5281/zenodo.18789010); **no direct approval announcement found** | none needed | **Later**: client S, server M. The official ToIP interop point |
| **KERI / ACDC / CESR v1.0** | Key event logs, authentic chained data containers, composable event streaming | **Approved by ToIP Steering Committee 21 Jan 2026**; KERI Foundation pursuing IETF after GDC26 (Sep 2026) | THCLab `keri-core`/`keri-controller`/`teliox` 0.18.0, `cesrox` 0.1.8, `said` 0.5.4: all **EUPL-1.2**; WebOfTrust `cesride` stale (2024). Reference impl is keripy 1.1.17 (Python) | **Skip** |
| **vLEI** | GLEIF organizational identity on KERI/ACDC | 2026 status not researched in detail | — | Skip |
| **Governance frameworks** | ToIP GF metamodel | — | — | Documentation, not code |

The first Implementers Drafts of TSP and TRQP came out in April 2024.

## Where Trust Graph fits

ToIP's own model of the "decentralized trust graph" (arXiv 2607.10747): agents
perform trust tasks over DIDComm or TSP, and membership of a verifiable trust
community is checked via TRQP against a trust registry network such as the
**Ayra Trust Network**. Trust Graph is complementary:

- **ToIP answers "is this entity authorized by governing body X?"** (registries,
  governance, binary or role-based).
- **Trust Graph answers "how much do the agents I trust rate this entity, about
  this topic?"** (peer, agent-centric, graded, no global score).

So Trust Graph is a **trust layer for agent ratings** that can (a) consume TRQP
answers as one more signal in the Agent Lens, (b) expose its rollups through a
TRQP-shaped read endpoint, and (c) ship atoms over TSP between agents. The TSP 1.0
announcement is titled "A Trust Layer for the Age of AI Agents" (Wenjing Chu,
4 Nov 2026), which is exactly the audience for agent-centric trust ratings. The
First Person Project white paper (v1.0, Sep 2025) builds personhood credentials and
trust graphs on ToIP/TSP concepts: a likely ally.

## Integration plan

1. **Now:** nothing ToIP-specific. did:webvh (DIF/ToIP Recommended) is already the
   ToIP-aligned identity step; see `did-methods`.
2. **TRQP client** (S): `trust registry query --registry <url> --entity <did>
   --authorization <x>`; result can be turned into an atom from the user's
   perspective or fed to `trust lens` as an input signal. Exact REST paths and
   payloads: read the v2.0 spec (not captured in research).
3. **TRQP server** (M): `trust serve --trqp` exposes a user's rollups read-only.
   This is a server role; keep it out of the default build.
4. **TSP transport** (M–L): `trust send` / `trust recv --transport tsp` via
   `tsp_sdk` behind a `tsp` cargo feature, in the CLI crate only. Atoms stay VC 2.0
   + eddsa-jcs-2022; TSP only carries them. Pre-1.0 SDK: pin exactly.
5. **Governance doc** (S, docs): a Trust Graph governance framework page mapping
   the GF metamodel onto atom `content` topics.

## Why not KERI/ACDC, and why TSP over DIDComm

- KERI needs CESR, KELs and witnesses, and the only active Rust stack is EUPL-1.2
  (weak copyleft) next to an Apache-2.0 CLI. Payoff for agent ratings is low unless
  the users are vLEI/GLEIF organizations. Resolve **did:webs** through a universal
  resolver instead.
- If one agent-messaging transport is added, pick **TSP**: ToIP 1.0, AI-agent
  framing, maintained Rust SDK by the spec authors, MIT/Apache. DIDComm v2's sicpa
  crate is dormant (0.4.1, 2023); use Affinidi's `affinidi-messaging-didcomm`
  0.17.0 only if Aries/ACA-Py interop is demanded.

## References

- `references/toip-details.md`: sources, open questions and the facts not yet
  verified, per component.
- Related: `standards-map` (ordering), `did-methods` (did:webvh, did:webs).
