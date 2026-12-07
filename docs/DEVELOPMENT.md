# Development

The repo's policies for people and agents. Read `AGENTS.md` first. Test
commands and rules: `docs/agents/testing.md`. The PR fleet's policy files are
in `docs/agents/`.

## Branches

- `main` is the published branch. `next` is the new generation (the Rust
  monorepo) and is being brought into shape before it merges into `main`
  (PR #46).
- Until then the PR fleet works on `next`: `AOS_BASE_BRANCH="next"` in
  `.aos-pr-skills.env`. Every fleet PR targets `next`. When `next` merges,
  change `AOS_BASE_BRANCH` to `main` in the same PR.
- The primary checkout stays on `next`. T3's auto-pull only follows the
  default branch, so after a merge wave the director may run
  `git pull --ff-only origin next` in the primary checkout, and only when
  `scripts/primary-dirty.sh` reports it clean. This is the one exception to
  "never pull in the primary checkout".
- PR titles and commit subjects use
  [Conventional Commits](https://www.conventionalcommits.org) (`feat: …`,
  `fix: …`, `docs: …`, `chore: …`; `!` for a breaking change): release-plz
  reads them ([`releasing.md`](releasing.md)). The fleet lands PRs as merge
  commits (`pr-merge-land.sh` never squashes), so every commit's subject
  counts.

## Worktrees

- Every change is made in a worktree, never in the primary checkout.
- Under T3, a seat's thread gets its own worktree from T3. Outside T3, cut one
  with `.agents/skills/pr-protocol/scripts/create-worktree.sh <slug>`; it goes
  under `.claude/worktrees/<slug>` (gitignored).
- A reviewer reads a PR in a detached tree:
  `git worktree add --detach .claude/worktrees/review-<pr> <head-sha>`.
- Reaping: `git worktree remove <path>` once its PR has merged or closed and
  the tree is clean. Never remove a dirty tree: it may hold another seat's
  work. `git worktree prune` clears records of trees already deleted.
- Each tree has its own `target/`. A first `cargo build` in a new tree takes a
  few minutes; that is expected.

## Trees

The top-level trees a sweep covers:

- `crates/`: the Rust crates (core, CLI, wasm, node).
- `bindings/`: the shared TypeScript types.
- `tests/js/`: the JavaScript smoke, interop, types and benchmark tests.
- `scripts/`: build, purity, publish and verify scripts.
- `schema/`, `test-vectors/`: the published v1 format and golden files.
- `docs/`: product docs, roadmap, research, factory notes.
- `.github/`: CI, release and npm workflows.
- Root files: `README.md`, `AGENTS.md`, `Cargo.toml`, `package.json`,
  `install.sh`, `dist-workspace.toml`, `release-plz.toml`, `deny.toml`,
  `.aos-pr-skills.env`.
- `.agents/skills/`: the pr-* skills (upstream copies) and the project skills.

## Docs-only PRs

A PR whose every changed file is Markdown (`*.md`) outside `.agents/` signs
off with no review rounds and lands as is, with no CI run. A change to
`schema/`, `test-vectors/`, `.github/`, `.agents/` or any code file is not
docs-only, even when small.

## Versions

None: skip this step. Versions are bumped by release-plz from Conventional
Commit titles, not by the merger ([`releasing.md`](releasing.md)).

## Node versions

- **The floor is Node 22.** Node 22 is the oldest Node release line that
  still gets updates (Node 20 reached end of life in April 2026), so the
  packages work in every Convex Node runtime that is still maintained. Both
  packages already declare `>= 22`. Raising the floor drops users on the
  older line: it is a breaking change, and it needs a reason and a `!`
  commit.
- **Where it is set.** The `engines.node` fields in `package.json`,
  `crates/trustgraph-node/package.json` and
  `crates/trustgraph-wasm/package.json` (`>= 22`), and `.tool-versions`
  (`node 22`). Check: `grep -rn '"node": ">=' package.json crates/*/package.json`.
  To move the floor, change all four files, plus the `node:22-slim` image
  in `.github/workflows/npm.yml`.
- **Locally.** mise reads `.tool-versions` before `.nvmrc`, so a mise shell
  runs the floor. nvm and shells without mise read `.nvmrc`, which says
  `lts/*` (the latest LTS).
- **CI** tests both. The `wasm` and `node-<os>` jobs run their suites on the
  latest LTS (`.nvmrc`), then run the smoke tests again on the floor
  (`.tool-versions`). The `node-<os>` jobs also run interop on the floor,
  on all three OSes. `npm.yml` runs the published addon's smoke test on
  `node:22-slim`.

## Review focus

A defect is:

- wrong behavior, a crash or panic on user input, or an `unwrap` on data from
  outside the process;
- any change to signed bytes, IDs, canonicalization or the v1 format that the
  PR does not name as intended;
- I/O, clock or randomness added to `trustgraph-core`;
- protocol logic in the CLI or the bindings instead of the core;
- a public item without docs, or a user-visible change without its README or
  `docs/` update;
- a test that cannot fail, or a weakened or deleted test;
- a breaking change to CLI flags, JSON output or the JS API without `!` in
  the title.

Left to the owner: naming and wording preferences, roadmap priority, and any
change in the human-gated signing files (`AGENTS.md`, "Rules every role
follows").
