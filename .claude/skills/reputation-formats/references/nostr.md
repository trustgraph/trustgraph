# Nostr: NIP-85 Trusted Assertions and NIP-32 Labels

## NIP-85 Trusted Assertions

https://github.com/nostr-protocol/nips/blob/master/85.md. Marked `draft` `optional`.
Most deployed WoT-score exchange format in 2026: Amethyst v1.06.0 (Mar 2026)
publishes and consumes it; providers include Brainstorm/Grapevine (GrapeRank,
PageRank), wot-scoring (Go) and nostr-veil (LSAG ring-signature privacy WoT). The
spec standardizes outputs, not algorithms.

| Kind | Subject (`d` tag) | Tags |
|---|---|---|
| 30382 | `<pubkey>` (user) | `rank` (0–100), `followers`, `first_created_at`, `post_cnt`, `reply_cnt`, `reactions_cnt`, `zap_amt_recd`, `zap_amt_sent`, `zap_cnt_recd`, `zap_cnt_sent`, `zap_avg_amt_day_recd`, `zap_avg_amt_day_sent`, `reports_cnt_recd`, `reports_cnt_sent`, `t`, `active_hours_start`, `active_hours_end` |
| 30383 | `<event_id>` | `rank`, `comment_cnt`, `quote_cnt`, `repost_cnt`, `reaction_cnt`, `zap_cnt`, `zap_amount` |
| 30384 | `<event_address>` | same as 30383 |
| 30385 | `<i-tag>` (NIP-73 identifier: books, locations, movies, websites, hashtags) | `rank`, `comment_cnt`, `reaction_cnt`; plus NIP-73 `k` tags |
| 10040 | user's declared providers | entries `["<kind:tag>", "<service pubkey>", "<relay hint>"]`, e.g. `["30382:rank", …]`; private entries NIP-44-encrypted in `content` |
| 0 | service key profile | describes who controls the key and what its algorithm does |

Assertion events are addressable (`d` = subject), `content` empty in the example,
optional `p`/`e`/`a` relay-hint tags matching `d`. **Signed by service provider
keys; one key per algorithm, and personalized algorithms need a key per user or
point of view.**

### Fit with Trust Graph

The Agent Lens is exactly a "personalized algorithm": one lens root = one point of
view = one NIP-85 service key. Export **rollups**, not raw atoms.

| NIP-85 | From | Lossiness |
|---|---|---|
| kind | 30382 if target maps to a Nostr pubkey; 30385 if target is a website URL or hashtag (NIP-73 `i` form); others: skip | DIDs that aren't bridged to npubs can't be expressed |
| `d` | target pubkey (hex) or NIP-73 identifier | requires target mapping |
| `rank` | lens score → 0–100. **Decision needed:** `round((score+1)*50)` (keeps distrust below 50) vs `round(max(score,0)*100)` (clamps distrust to 0) | precision 9 sig figs → integer; distrust semantics depend on choice |
| `t` | `content` / `--topic` (30382 only) | other kinds have no topic tag; topic-specific lenses need separate keys or are lossy |
| signer | a **separate secp256k1 key** per lens root (and per topic, if topics get their own algorithm identity) | — |
| kind 0 profile | describes "Trust Graph Agent Lens, root <did>, topic, depth, decay" | — |
| confidence, raters, hops, atom IDs | no standard tags | dropped (custom tags possible but unread by clients) |

**Key bridge.** Nostr uses secp256k1 Schnorr; Trust Graph uses Ed25519. Publish a
signed link: a Trust Atom (or VC) from the did:key asserting control of the npub,
and ideally a Nostr event from the npub pointing back to the DID. The atom format
for this is a design decision (e.g. `target = nostr:npub…`, `content =
"controls-key"`, proposal). Store the secp256k1 secret in the keystore with the
same `0600` rules.

**Import** (`trust import --format nip85 --provider <npub>`): kind 30382 → atom
`source = nostr:<provider npub>` (unsigned, `extra.via=nip85`), `target =
nostr:<pubkey>`, `value = rank/50 - 1` (or `rank/100`, matching the export rule),
`content = t` if present.

Crates: `nostr` 0.45.9 / `nostr-sdk` 0.45.7 (MIT). Network and signing in the CLI
crate behind a `nostr` feature. Risk: new signing key type → **signing code:
human-gated**.

## NIP-32 Labeling

https://github.com/nostr-protocol/nips/blob/master/32.md. `draft` `optional`.

- Kind **1985**. Namespace `["L", "<namespace>"]` (reverse-domain recommended; `ugc`
  for user content; `#`-prefixed namespaces map to standard tags). Label
  `["l", "<label>", "<namespace>"]`; each `l` should carry a mark matching an `L`.
- Targets: one or more of `e`, `p`, `a`, `r` (relay/URL), `t` (topic); relay hints
  with `e`/`p`. Longer explanation in `content`. Labels may also be self-reported on
  other kinds. **No quality/confidence convention is defined.**

Atom → NIP-32 (raw atoms, not rollups): `L = net.trustgraph` (proposal),
`l = content` (or `trust`/`distrust` from the sign of `value`), target tag from
`target` (`p` for bridged npubs, `r` for URLs), `content` = human sentence plus atom
ID. **Value magnitude is lost** unless carried in a custom tag. Signed by the user's
bridged npub, which makes it the user's own statement (unlike NIP-85 provider keys).
