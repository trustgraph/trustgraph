# Releasing

One version covers everything: `workspace.package.version` in `Cargo.toml`.
A release is one git tag, `vX.Y.Z`, and ships:

| What | Where | Built by |
|---|---|---|
| `trustgraph-core`, `trustgraph-cli` | crates.io | release-plz ([`release-plz.yml`](../.github/workflows/release-plz.yml), [`release-plz.toml`](../release-plz.toml)) |
| `trust` binaries for Linux (glibc and musl), macOS (x86_64, Arm) and, experimentally, Windows (x86_64); shell and PowerShell installers; checksums and build attestations | GitHub Release | dist ([`release.yml`](../.github/workflows/release.yml), generated from [`dist-workspace.toml`](../dist-workspace.toml)) |
| `@trustgraph/trustgraph` (native, 8 per-platform packages plus the root: macOS x86_64 and Arm, Linux glibc and musl on x86_64 and Arm, and, experimentally, Windows `x86_64-pc-windows-msvc` and `aarch64-pc-windows-msvc`) and `@trustgraph/trustgraph-wasm` | npm, with provenance | [`npm.yml`](../.github/workflows/npm.yml) |
| CHANGELOG.md, version bump | release PR | release-plz |

`trustgraph-wasm` and `trustgraph-node` are `publish = false` on crates.io;
they ship only through npm. The versions in their `package.json` files are
overwritten from the tag when publishing, so they never need editing.

## Cutting a release

1. Merge work into `main` with [Conventional Commits](https://www.conventionalcommits.org)
   titles (`feat: …`, `fix: …`, `feat!: …` for a breaking change). release-plz
   uses them to pick the next version and write the CHANGELOG. Before 1.0 a
   breaking change bumps the minor version.
2. On every push to `main`, release-plz opens or updates a release PR
   (label `release`) that bumps the version and adds a CHANGELOG entry. Read the CHANGELOG in it, edit it
   if you like, and wait for CI.
3. Merge the release PR. release-plz then publishes `trustgraph-core` and
   `trustgraph-cli` to crates.io and pushes the tag `vX.Y.Z`. It publishes in
   dependency order: `trustgraph-core` first, then `trustgraph-cli`.
4. The tag starts two workflows:
   - **Release** (dist): builds the seven `trust` archives and the
     installers, and creates the GitHub Release with notes from CHANGELOG.md
     (see [The CHANGELOG](#the-changelog)).
   - **npm**: builds the native addon for eight targets, smoke-tests it on
     glibc and musl Linux (x86_64 and Arm), macOS and Windows, builds the
     WebAssembly package, and publishes all ten npm packages.
5. Check the [release page](https://github.com/trustgraph/trustgraph/releases),
   [crates.io](https://crates.io/crates/trustgraph-cli) and
   [npm](https://www.npmjs.com/package/@trustgraph/trustgraph).

A version with a suffix (`v1.0.0-rc.1`) is a prerelease: the GitHub Release is
marked as one, and npm publishes under the `next` tag.

Every publish step skips what is already published, so a release that failed
half way can be re-run from the Actions tab.

### The CHANGELOG

[`CHANGELOG.md`](../CHANGELOG.md) is one file at the repo root, in the
[Keep a Changelog](https://keepachangelog.com) format.

- **release-plz writes it.** Each release PR adds a `## [X.Y.Z]` entry (with
  the date) under `## [Unreleased]`, built from the Conventional Commits since the
  last release (and would create the file if it were missing). Anything
  written under `## [Unreleased]` by hand is kept and lands at the end of that
  new entry, so a note added there goes out with the next release.
- **dist reads it.** dist finds the root `CHANGELOG.md`, takes the section
  whose heading starts with the tag's version, and puts it under "Release
  Notes" in the GitHub Release body. With no matching section, the Release
  carries only the install instructions and the artifact list, so check that
  the release PR's entry carries the version heading.
- **Windows.** The file is seeded with an `[Unreleased]` note that the
  Windows artifacts are experimental, so the first release's notes say so.
  After that release, add the note again under `[Unreleased]` for as long as
  Windows stays experimental.

Sources: release-plz composes the file in
[`changelog.rs`](https://github.com/release-plz/release-plz/blob/b3fa0100a98be1d660bb6a0bedd70227f81c2b05/crates/release_plz_core/src/changelog.rs)
(`compose_changelog`) and creates a missing one in
[`updater.rs`](https://github.com/release-plz/release-plz/blob/b3fa0100a98be1d660bb6a0bedd70227f81c2b05/crates/release_plz_core/src/command/update/updater.rs);
dist reads it in
[`announce.rs`](https://github.com/axodotdev/cargo-dist/blob/v0.33.0/cargo-dist/src/announce.rs)
and [`axoproject/src/changelog.rs`](https://github.com/axodotdev/cargo-dist/blob/v0.33.0/axoproject/src/changelog.rs)
(with [parse-changelog](https://github.com/taiki-e/parse-changelog)).

### Without release-plz

Bump `workspace.package.version`, commit, then (cargo 1.90 or later, which
publishes several packages in dependency order):

```sh
cargo publish -p trustgraph-core -p trustgraph-cli
git tag vX.Y.Z && git push origin vX.Y.Z
```

The GitHub Release notes come from the `## [X.Y.Z]` entry in CHANGELOG.md:
write it before you tag.

## One-time setup

None of this exists yet. Until it does, the release workflows skip (release-plz)
or never run (they need a tag); pull requests need no secrets.

1. **Package names.** Confirm `trustgraph-core` / `trustgraph-cli` on crates.io
   and the `@trustgraph` scope on npm (an open question in the
   [roadmap](plan/README.md)). Create the `trustgraph` organization on
   [npmjs.com](https://www.npmjs.com/org/create) to own the scope.

2. **release-plz token** (`RELEASE_PLZ_TOKEN`). Tags and PRs created with the
   default `GITHUB_TOKEN` do not start other workflows, so release-plz needs
   its own token. Create a
   [fine-grained personal access token](https://github.com/settings/personal-access-tokens/new)
   (ideally on a bot account, which becomes the PR author) for
   `trustgraph/trustgraph` with **Contents** and **Pull requests**:
   read and write. Save it as the repository secret `RELEASE_PLZ_TOKEN`
   (Settings → Secrets and variables → Actions). A GitHub App token works too;
   see the [release-plz docs](https://release-plz.dev/docs/github/token).

3. **crates.io.** New crates cannot use trusted publishing, so the first
   release needs a token:
   - Create an [API token](https://crates.io/settings/tokens) with the
     `publish-new` and `publish-update` scopes, limited to `trustgraph-*`, and
     save it as the secret `CARGO_REGISTRY_TOKEN`.
   - After the first release, open each crate's settings on crates.io
     (`trustgraph-core`, `trustgraph-cli`) → Trusted Publishing → add GitHub:
     owner `trustgraph`, repository `trustgraph`, workflow
     `release-plz.yml`. Then delete the `CARGO_REGISTRY_TOKEN` secret and the
     token; release-plz switches to trusted publishing on its own.

4. **npm.** New packages cannot use trusted publishing either:
   - Create a [granular access token](https://www.npmjs.com/settings/~/tokens/granular-access-tokens/new)
     with read and write access to the `@trustgraph` scope (and "bypass
     two-factor authentication" for publishing) and save it as `NPM_TOKEN`.
   - After the first release, for each of the ten packages
     (`@trustgraph/trustgraph`, `@trustgraph/trustgraph-wasm`, and the eight
     `@trustgraph/trustgraph-<platform>` packages) open Settings → Trusted
     Publisher → GitHub Actions: organization `trustgraph`, repository
     `trustgraph`, workflow `npm.yml`. Then delete `NPM_TOKEN` and the
     token, and set each package to "require two-factor authentication and
     disallow tokens". Provenance is published either way.

5. **Optional:** protect `v*` tags and the `main` branch so that only the
   release-plz token (or admins) can create release tags.

Windows support is experimental: built and tested in CI, not tried by hand.
Releases include the Windows binary, the PowerShell installer and the Windows
npm packages (`x86_64-pc-windows-msvc` and `aarch64-pc-windows-msvc`). CI
smoke-tests the x86_64 npm package; the Arm64 one is cross-built and not
run.

## Checking the pipeline without publishing

- **Every pull request** runs `dist plan` (the Release workflow), and
  `cargo-deny` and coverage (CI).
- **Pull requests that touch `npm.yml`** or the npm build, and manual runs
  (Actions → npm → Run workflow), build and test every npm package and run
  `pnpm publish --dry-run` for each. On macOS and Windows they also pack
  `@trustgraph/trustgraph` with `npm pack`, install the tarball in a scratch
  project and require it (`tests/js/pack.mjs`; the recipe is in
  [`crates/trustgraph-node/README.md`](../crates/trustgraph-node/README.md)).
  They check that the root package packs no `.node` and that the WebAssembly
  package ships every file its `types` and `exports` name, and the type
  files those re-export (`tests/js/pack-wasm.mjs`).
- **Publish credentials reach tag pushes only.** The `Package …` jobs build,
  assemble and dry-run publish each package on every run, with no
  credentials, and upload the result. On a tag push, the `Publish …` jobs
  download it and publish it: they are the only jobs with `id-token: write`
  and `NPM_TOKEN`, and they restore no cache and install no dependencies.
  Pull request runs and manual runs skip them.
- Locally:

  ```sh
  cargo publish --dry-run -p trustgraph-core -p trustgraph-cli
  dist plan                       # what a release would contain
  dist build --artifacts=all      # archives and installers for this machine, in target/distrib
  cargo deny check
  ```

  The `cargo publish` dry run needs cargo 1.90 or later: it packages
  `trustgraph-core` and checks `trustgraph-cli` against that local copy. On
  its own, `cargo publish --dry-run -p trustgraph-cli` fails ("no matching
  package named `trustgraph-core` found") until `trustgraph-core` is on
  crates.io: a published crate's path dependencies become crates.io
  dependencies, and `trustgraph-cli` depends on `trustgraph-core`.

  Install dist with `cargo install --locked cargo-dist` or from its
  [releases](https://github.com/axodotdev/cargo-dist/releases), at the version
  in `dist-workspace.toml`.

## Changing the release setup

- **dist:** edit `dist-workspace.toml`, then run `dist generate` to rewrite
  `.github/workflows/release.yml`. Never edit `release.yml` by hand: the
  Release workflow fails on pull requests when it is out of date. That is also
  why Dependabot skips it; bump its actions in `[dist.github-action-commits]`.
  To upgrade dist, change `cargo-dist-version` and run `dist generate` with
  that version.
- **Action pins:** every `uses:` in `ci.yml`, `npm.yml`, `release.yml` and
  `release-plz.yml` is pinned to a full commit SHA, with the tag it was taken
  from as a comment (`actions/checkout@<sha> # v7`). `ci.yml` is pinned too
  because it shares caches with the jobs that build the npm packages: its
  runs on `main`, the default branch, save pnpm store caches (setup-node's
  `cache: pnpm`, keyed by OS, CPU and `pnpm-lock.yaml`) that a tag run of
  `npm.yml` restores, so a compromised tag there could reach what is
  published to npm (#167). Its Rust caches are not shared: `rust-cache` keys
  them by job id and by `RUSTFLAGS`, and both differ between the two
  workflows. `scripts/check-action-pins.sh`, in `ci.yml`'s `lint` job, fails
  on a `uses:` in `.github/workflows/` not pinned to a full SHA (local `./`
  actions excepted; #255). It parses each file as YAML with Ruby's stdlib
  Psych (#325) and reads every `uses` key in every mapping, however YAML
  spells it; a `docker://` image fails too. A file it cannot read as one
  UTF-8 YAML document, or a `uses` value that is not a string, fails closed;
  its header lists the cases.
  Dependabot bumps the pins in `ci.yml`, `npm.yml` and `release-plz.yml`. For
  `release.yml`, put the new `"<sha> # <tag>"` in
  `[dist.github-action-commits]` and run `dist generate`.
  `dtolnay/rust-toolchain` is pinned to a commit of its `stable` branch with
  `toolchain: stable` (`ci.yml`'s `msrv` job: its `1.85` branch); Dependabot
  ignores it, so bump it by hand. Find a tag's commit with
  `gh api repos/<owner>/<repo>/commits/<tag> --jq .sha`. Every
  `actions/checkout` sets `persist-credentials: false`, so the job token is
  not left in `.git/config` while later steps run.
- **Targets:** the `trust` binaries are listed in `dist-workspace.toml`; the
  native npm targets in `crates/trustgraph-node/package.json` (`napi.targets`)
  and the matrix in `npm.yml`.
- **install.sh** is the stable `curl | sh` entry point. It downloads and runs
  `trustgraph-cli-installer.sh` from the release (dist's installer: platform
  detection, checksums, PATH setup) and falls back to building with cargo.
