# IETF Reputons (RFC 7071)

"A Media Type for Reputation Interchange", Proposed Standard, November 2013.
https://www.rfc-editor.org/rfc/rfc7071. Media type `application/reputon+json` (no
parameters). Stable but dormant: implement because it is on the roadmap (Phase 1)
and trivial, expect little real-world consumption.

## Structure

```json
{
  "application": "baseball",
  "reputons": [
    { "rater": "RatingsRUs.example.com", "assertion": "is-good",
      "rated": "Alex Rodriguez", "rating": 0.99, "sample-size": 50000 }
  ]
}
```

| Member | Type | Required | Rule |
|---|---|---|---|
| `rater` | string | yes | entity providing the data, "typically a DNS domain" |
| `assertion` | string | yes | keyword for the claim being rated |
| `rated` | string | yes | subject; syntax defined by the application |
| `rating` | number | yes | 0.0–1.0 inclusive; ≤ 3 decimals recommended; meaning of 0/1 defined per assertion |
| `confidence` | number | no | 0.0–1.0 |
| `normal-rating` | number | no | 0.0–1.0 |
| `sample-size` | uint64 | no | number of data points |
| `generated` | uint | no | seconds since 1970-01-01T00:00Z |
| `expires` | uint | no | seconds since epoch |

Applications may add extension members (names should be prefixed with the
application name, e.g. `trustgraph-value`). Each member at most once. IANA keeps a
"Reputation Applications" registry (IETF Review or Specification Required); a
registration must define subject syntax and list assertions with the meaning of 0.0
and 1.0. **Registering `trustgraph` is optional and a maintainer decision.**

## Atom → reputon

| Reputon | From | Lossiness |
|---|---|---|
| `application` | constant `"trustgraph"` (unregistered) | — |
| `rater` | `source` | none (DID instead of DNS name; allowed, application-defined) |
| `assertion` | `content`; if absent, `"trust"` (proposal) | content with commas/spaces is not a "keyword": slug it and keep the original in `trustgraph-content` |
| `rated` | `target` | none |
| `rating` | `(value + 1) / 2`, rounded to 3 decimals | **lossy**: 9 sig figs → 3 decimals; distrust becomes < 0.5, which RFC readers may read as "weak support" rather than distrust. Keep exact value in `trustgraph-value` |
| `confidence` | rollups: `extra.confidence` | raw atoms: omit |
| `sample-size` | not available (rollup atoms don't carry `raters`) | omit, or add `raters` to rollups first |
| `generated` | `timestamp` → integer seconds | sub-second precision dropped |
| `expires` | none | — |
| extension `trustgraph-id` | atom ID `Qm…` | lets consumers fetch and verify the signed credential |
| `extra`, signature | — | **dropped** (or `trustgraph-extra-<k>` members, proposal) |

Atoms **without `value`** cannot produce a valid reputon (`rating` is required):
skip with a warning on stderr (proposal; alternative: error).

Grouping: one `application` object per invocation, all atoms in `reputons`. NDJSON
input → one JSON document out (not NDJSON), since RFC 7071 is a single object.

## Reputon → atom (import, optional)

`source = rater`, `target = rated`, `content = assertion`, `value = 2*rating - 1`
(or exact `trustgraph-value` if present), `timestamp = generated`. Unsigned atom with
`extra.via = "reputon"`. Round trip is **lossless only with the `trustgraph-*`
extension members present**.

## Tests to require

- Property: for all atoms with a value, `import(export(atom))` == atom when
  extensions are kept.
- `rating` always within 0..1; negative values map below 0.5; `-1 → 0`, `0 → 0.5`,
  `1 → 1`.
- Golden file of one export (snapshot, L4).
