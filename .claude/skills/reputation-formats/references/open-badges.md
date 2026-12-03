# Open Badges 3.0 (brief)

**Not re-verified in the 2026-12-02 research.** From prior knowledge: Open Badges
3.0 (1EdTech, with CLR 2.0) is a final 1EdTech spec built on the W3C VC data model
(originally VCDM 1.1, moving to 2.0). Spec: https://www.imsglobal.org/spec/ob/v3p0/
(check before use). Low relevance except as an **import source of "achievement"
claims** that the Agent Lens could weight.

## How it relates

- An OB 3.0 badge is a VC whose subject holds an achievement. It is an
  *issuer → holder* credential, not a peer rating, and carries no trust value.
- Signing varies by issuer (Data Integrity suites, often eddsa-rdfc-2022, or
  VC-JOSE/JWT). Trust Graph's verifier only accepts eddsa-jcs-2022, so verifying
  badges needs the optional `ssi`-based foreign-credential verifier (research Tier 2,
  item 7: "verify foreign VCs as evidence").

## Mapping sketch (import as evidence, proposal)

| Atom | From |
|---|---|
| `source` | badge issuer DID/URL |
| `target` | credential subject id (the earner) |
| `content` | achievement name or criteria URL |
| `value` | none, or a user-configured constant (badges assert, they don't grade) |
| `timestamp` | `validFrom` |
| `extra` | `via=openbadges3`, `credential=<id or URL>`, `achievement=<id>` |

Store unsigned, keep the original credential alongside so the lens can require
"verified evidence" later. Effort M (mostly the foreign-VC verification).
