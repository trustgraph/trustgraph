# Adopting the factory in a product repo

The files in this folder are the **spoke**: the thin layer a product repo
keeps. They are written for `trustgraph/trustgraph-rust-cli`; adjust paths
for other repos. Everything else stays in the factory.

| File | Purpose |
|---|---|
| `CLAUDE.md`, `AGENTS.md` | Project facts for any coding agent: build/test commands, crate map, rules |
| `CONTRIBUTING-AI.md` | The project's AI contribution policy |
| `.claude/settings.json` | Registers the factory marketplace **pinned to a commit**, enables its plugins, denies edits to agent config |
| `.factory/stop-gate` | The fast gate the agent must pass before it stops |
| `.factory/frozen-paths` | Extra paths agents may not edit (signing code, schema) |
| `.github/workflows/factory.yml` | Label-, schedule- and dispatch-triggered runs, plus `oracle-diff` on every PR |
| `.github/CODEOWNERS` | Humans own tests, signing code, CI and agent config |
| `deny.toml` | `cargo deny` policy |

## Steps

1. **Pick a factory commit** and replace every `FACTORY_SHA` with it
   (`git ls-remote https://github.com/harlantwood/factory main`).
2. **Create a GitHub App** for the factory (one per org is fine):
   - Repository permissions: Contents **read & write**, Issues **read &
     write**, Pull requests **read & write**, Checks read, Metadata read.
     **No** Workflows, Administration or Secrets permission.
   - No webhook. Install it on the product repo only.
   - Repo secrets: `FACTORY_APP_ID`, `FACTORY_APP_PRIVATE_KEY`,
     `ANTHROPIC_API_KEY`.
3. **Branch rules** on the default branch (ruleset): require a PR, one
   approval, code-owner review, approval of the most recent push, and the CI
   checks including `oracle-diff`. Bypass list: empty.
4. **Labels**: `factory:go`, `factory:plan-ready`, `factory:plan-approved`,
   `factory:blocked`, `factory:needs-human`, `factory:proposed`,
   `factory:triage`, `ai-generated`, `spec-change`,
   `needs-human-dep-review`.
5. Copy the files in, open a PR, and merge it **by hand** (this PR changes
   the oracle's guards, so a human writes and reviews it).
6. First run: pick a small `tests` or `docs` issue, label it `factory:go`,
   and watch the run live.

Bumping the factory later is a one-line-per-place PR that changes
`FACTORY_SHA`, reviewed like any dependency bump.
