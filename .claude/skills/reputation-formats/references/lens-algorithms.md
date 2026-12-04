# Lens algorithms: Trust Cascade vs EigenTrust, Appleseed, personalized PageRank

Context: roadmap Phase 5 "Lens research: compare the cascade with EigenTrust and
Appleseed; study Sybil resistance". Research finding: **no healthy Rust library to
depend on** (`openrank-sdk` 0.2.2, last publish 2025-08-21, 16 recent downloads).
Implement candidates directly in `graph.rs` (the algorithms are small) and cite the
papers. Algorithm descriptions below are background knowledge, not from the research
notes: check the papers before implementing.

## The current Trust Cascade (from `graph.rs`)

1. Edges: atoms with a value; topic-filtered if `--topic`; latest rating per
   (source, target, content) wins; different contents averaged.
2. Reach: from the root (weight 1) along **positive** edges only; agent weight =
   strongest path = product of edge values × `decay` per hop after the first.
   Distrust is shown but never propagated.
3. Score: the root's own rating if any; else weighted average of reachable raters'
   ratings (weights × decay). `confidence` = weight of the most trusted rater.
4. `depth` (default 3) bounds path length; `decay` default 0.5.

Properties: agent-centric (no global score: a design principle), deterministic,
bounded depth, max-path (not sum-of-paths) weights.

## Candidates to compare

| Algorithm | Idea (background) | Fit | Caveats |
|---|---|---|---|
| **EigenTrust** (Kamvar, Schlosser, Garcia-Molina, WWW 2003) | Normalize each peer's local trust to a row-stochastic matrix; global trust = principal eigenvector via power iteration, damped toward a set of pre-trusted peers | Global by design; **personalize** by using the lens root as the only pre-trusted peer | Negative ratings are clipped to 0 in normalization; sums over all paths (more Sybil-sensitive than max-path if attackers form dense clusters) |
| **Personalized PageRank** | Random walk with restart at the root | Natural agent-centric variant; same math family as EigenTrust; what NIP-85 providers (Grapevine) advertise | Choose restart probability ≈ role of `decay` |
| **Appleseed** (Ziegler & Lausen) | Spreading activation from a source node with energy split by edge weights and a spreading factor; local group trust metric | Explicitly local and attack-resistant by design; close in spirit to the cascade | Iterative with a convergence threshold; parameters to tune |
| **GrapeRank** (Nostr Brainstorm/Grapevine) | WoT scoring used by NIP-85 providers | Useful for comparing outputs with live Nostr scores | Spec standardizes outputs only; algorithm details not researched |

## How to run the comparison (task sketch)

- Add `--algorithm cascade|eigentrust|ppr|appleseed` (default stays `cascade`) behind
  a lens option; pure functions in `graph.rs`, no new dependencies.
- Fixtures: small hand-checked graphs (chains, cycles, distrust edges, a Sybil
  cluster attached by one edge), plus the existing 100k synthetic benchmark.
- Metrics: rank correlation between algorithms, score given to an injected Sybil
  cluster, runtime at 1k/10k/100k atoms (WASM and native; CI benchmark exists).
- Keep determinism: fixed iteration counts or tolerance with deterministic ordering;
  results must be byte-identical across WASM and native (Convex reactive queries).
- Output as research notes plus property tests; changing the default algorithm is a
  maintainer decision.
