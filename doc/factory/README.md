# Factory material for Trust Graph

The [factory](https://github.com/harlantwood/factory) is a project-agnostic
software factory, packaged as Claude Code plugins. It contains nothing
specific to Trust Graph. This repo brings the factory in and adds Trust Graph's
own knowledge on top: project skills in `.claude/skills/` add to the factory's
skills or override them.

All of this was first drafted inside the factory and then moved here, so the
factory stays generic.

## Project skills (active)

Claude Code loads these automatically when it works in this repo.

| Skill | Use it for |
|---|---|
| `standards-map` | What to integrate, in what order, what to skip, and how to evaluate a new standard |
| `vc-data-integrity` | VC 2.0 + `eddsa-jcs-2022` as implemented in `trustgraph-core`; test vectors; pitfalls; Bitstring Status List |
| `did-methods` | did:key, did:webvh (first integration), other methods, resolution, keeping the core free of I/O |
| `trust-over-ip` | Where Trust Graph fits in the ToIP stack; TSP, TRQP, KERI |
| `reputation-formats` | Field-by-field mappings from Trust Atoms to Reputons, LinkedClaims, NIP-85/NIP-32, ATProto labels, Open Badges; lens algorithms |
| `conformance-vc` | Running VC conformance checks against the `trust` CLI |
| `trust-cli-conventions` | `trust` CLI specifics that complement the factory's `rust-cli` skills: crate names, signing paths, CI commands, examples |

## Reference material (inactive)

None of this runs. It's kept here for when the factory is adopted.

- `adoption/`: the factory's product-repo templates, filled in for this repo
  (CLAUDE.md, `.claude/settings.json`, `.factory/frozen-paths`, CODEOWNERS,
  the `factory.yml` workflow, `deny.toml`). To adopt the factory, follow
  `adoption/README.md`: copy the files to the repo root and replace
  `FACTORY_SHA`.
- `provenance/`: a draft that signs merged factory PRs with the factory's
  `did:key` as Trust Atoms carrying an in-toto agent-run statement, and an
  autonomy score built from maintainers' ratings. The design is in
  `provenance/docs/dogfood-trust-graph.md`. The workflow was written as a
  reusable workflow hosted in the factory repo. Before turning it on, adapt
  its paths to this repo (it checks out `scripts/provenance.py` from the
  factory) and add the `FACTORY_TRUST_KEY` secret.
- `trust-ecosystem/backlog.md`: 12 issue drafts, in `standards-map` order.
- `research/`: the original research report ("Software factory for Trust
  Graph") and its notes. The factory keeps only the general notes.
- `learnings/`: lessons from factory runs on this repo.
- `plan-trustgraph-rust-cli-3.md`: a dry run of the factory's planner on #3.
