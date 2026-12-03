# trust-ecosystem

Reference knowledge about the decentralized-trust ecosystem, so the factory builds
Trust Graph's `trust` CLI to fit it: W3C Verifiable Credentials 2.0, Data Integrity
and `eddsa-jcs-2022`, DIDs (did:key, did:webvh and others), Bitstring Status List,
Trust over IP (TSP, TRQP, KERI), LinkedClaims, Reputons, Nostr and AT Protocol trust
signals.

The skills load on demand when a task touches these topics. Each `SKILL.md` is
short, and the detail is in its `references/`.

| Skill | Use it for |
|---|---|
| `standards-map` | What to integrate, in what order, what to skip, and how to evaluate a new standard |
| `vc-data-integrity` | VC 2.0 + eddsa-jcs-2022 as implemented in `trustgraph-core`; test vectors; pitfalls; Bitstring Status List |
| `did-methods` | did:key, did:webvh (first integration), other methods, resolution, keeping the core free of I/O |
| `trust-over-ip` | Where Trust Graph fits in the ToIP stack; TSP, TRQP, KERI |
| `reputation-formats` | Field-by-field mappings from Trust Atoms to Reputons, LinkedClaims, NIP-85/NIP-32, ATProto labels, Open Badges; lens algorithms |

`backlog.md` has 12 issue drafts for trustgraph-rust-cli, in standards-map order.

Facts are as of **2026-12-02**, from the factory's research notes and the
trustgraph-rust-cli code. Anything not verified is marked as such. To change the
map, propose the change through a learning entry; the `standards-map` skill
explains how.

```sh
claude plugin install trust-ecosystem@factory
```
