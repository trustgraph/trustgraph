# Architecture

## TL;DR

One pure Rust core with three thin wrappers. The core never does I/O, so the
same code runs on the command line, in Node, in browsers and Workers, and
inside reactive database queries (including Convex's), with identical results
everywhere.

```
trustgraph-core   pure Rust: no I/O, no async runtime, data in → data out
├── trustgraph-cli    `trust` binary: files, stdin/stdout, keystore, OS randomness
├── trustgraph-wasm   @trustgraph/trustgraph-wasm (wasm-bindgen): browsers, Workers, Deno, Convex queries
└── trustgraph-node   @trustgraph/trustgraph (napi-rs): native speed in Node and Convex Node actions
```

This is the standard layout for Rust tools that ship to JavaScript (swc,
Biome, oxc, Lightning CSS, resvg). It follows the CoreNexus architecture pass:
write the libraries in Rust, and don't shape them around any one host; Convex
is just another caller.

## A monorepo, Rust first

This repository is the Trust Graph monorepo. Every Trust Graph project lives
here, so the core and everything built on it change together, in one PR, with
one CI run:

- **`crates/*`** is a Cargo workspace. All protocol logic is Rust, in
  `trustgraph-core`.
- **`packages/*`** (plus the npm-facing crates) is a pnpm workspace, for
  TypeScript where it fits: web front ends, Convex functions, browser
  extensions, glue.
- **The rule across languages:** TypeScript calls the Rust core through the
  WebAssembly or native package. It never re-implements signing, IDs,
  canonicalization or scoring. One implementation means one behaviour.

## The one rule: the core does no I/O

`trustgraph-core` never touches files, the network, processes, environment
variables, the clock, or OS randomness, and it has no async runtime. Callers
pass everything in:

| The core needs | Callers supply it |
|---|---|
| Randomness (key seeds) | 32 random bytes, **or** the opt-in `random` feature (see below) |
| The current time (signing, rollups) | An RFC 3339 string or `jiff::Timestamp` |
| Data to score | Atoms and credentials as values: from files (CLI), database rows (servers), IndexedDB (browsers) |
| Feeds to verify | The text of `index.json` and `atoms.ndjson`, fetched however the host likes (the CLI uses a small blocking HTTPS client) |

Two things follow from this:

- **Portable.** The core builds unchanged for `wasm32-unknown-unknown`.
- **Deterministic.** The same inputs always give byte-identical outputs,
  including signatures (Ed25519 is deterministic). That is what reactive
  queries require (Convex re-runs queries and caches their results).

**Optional randomness.** The `random` cargo feature (off by default, on in all
three wrappers) adds `Keypair::generate` and `generateKeypair()`, using the OS
random number generator, or `crypto.getRandomValues` in WebAssembly. It is the
one deliberate exception, kept in `src/random.rs`. Generated keys are not
deterministic, so generate them in a client or an action, never inside a
reactive query. Passing your own seed to `keypairFromSeed` always works.

`scripts/check-core-purity.sh` enforces the rule in CI. It fails if the core's
source uses `std::fs`, `std::net`, `std::env`, `Timestamp::now`, `getrandom`
and the like (outside the feature-gated `src/random.rs`), or if its default
dependency tree gains `getrandom`, `rand`, `tokio`, `libc` or an HTTP client.
The tree is resolved for `wasm32-unknown-unknown`, `x86_64-unknown-linux-gnu`,
`x86_64-apple-darwin`, `x86_64-pc-windows-msvc` and the native package's
aarch64 and musl release targets, not the host, so the check catches
dependencies gated on Windows, macOS, aarch64 or musl and gives the same answer
on every machine. One edge is allowed: on aarch64, `sha2` reaches `libc`
through `cpufeatures`, for CPU feature detection, which is not I/O.
CI also builds the core alone with default features.

## One API, three wrappers

`trustgraph_core::api` is a JSON-shaped API (plain objects, camelCase fields).
Each wrapper exposes exactly these functions, so behaviour cannot drift
between them:

| Function | Purpose |
|---|---|
| `generateKeypair()` | New identity (`did:key`) from a secure random source; the only non-deterministic function |
| `keypairFromSeed(seed)` | Identity (`did:key`) from a 32-byte seed you supply |
| `parseAtom(item)` | Validate an atom, or extract it from a credential |
| `atomId(item)` | Atom ID (CIDv1, `bafkrei…`) |
| `credentialId(credential)` | Credential ID: the CID of the exact signed credential |
| `normalizeId(id)` | Any accepted ID form (`bafkrei…`, legacy `Qm…`, `ipfs://…`) to `bafkrei…` |
| `canonicalAtom(item)` | Canonical JSON (RFC 8785), exactly as hashed |
| `toCredential(atom)` | Unsigned W3C Verifiable Credential |
| `signAtom(atom, secret, created)` | Signed credential (`eddsa-jcs-2022`) |
| `verify(credential)` | `{valid, id, credentialId, issuer, atom}` or `{valid: false, error}` (`did:key` issuers) |
| `didDocumentUrl(did)` | Where a `did:web` document or `did:webvh` log is published (callers fetch it) |
| `resolveDidKey(did)` | The DID document of a `did:key` (one `Multikey`), resolved offline |
| `resolveDidWebvh(did, didLog, options)` | Verify a `did:webvh` log and resolve the DID (any version) |
| `verifyWith(credential, resolved)` | Verify against the issuer's fetched DID document or `{didLog}` ([identity](identity.md)) |
| `lens(items, root, options)` | The Agent Lens / Trust Cascade. `options.minValue` / `maxValue` filter by score; `explain: true` adds `via`, the ratings and hop-by-hop paths behind each score |
| `rollup(items, root, options, at)` | Lens results as atoms, ready to sign and share |
| `toReputons(items)` | Atoms as one IETF reputation response (RFC 7071), see [reputons](formats/reputon.md) |
| `fromReputons(response)` | The atoms in an IETF reputation response |
| `renderLens(items, root, format, options, labels)` | The lens drawn as Graphviz DOT (`"dot"`) or a Mermaid flowchart (`"mermaid"`) |
| `buildFeed(credentials, secret, updated)` | A [feed](feeds.md) (`{index, atoms}`) of your own signed atoms |
| `verifyFeed(index, atoms)` | `{valid, owner, updated, ids, atoms}` or `{valid: false, error}`, all or nothing (`did:key` owners) |
| `verifyFeedWith(index, atoms, resolved)` | The same, for any owner, against its resolved DID document or `{didLog}` |
| `signVcJwt(atom, secret, created)` / `verifyVcJwt(jwt)` | `application/vc+jwt` (VC-JOSE-COSE), the JOSE alternative to `signAtom` / `verify` |
| `verifyVcJwtWith(jwt, resolved)` | A `vc+jwt` against its issuer's resolved DID, as `verifyWith` |
| `toPeerTrust(items)` / `fromPeerTrust(credential)` | CAIP-261 `PeerTrustCredential`s |
| `toIjvCsv(items, options)` | OpenRank / EigenTrust `i,j,v` CSV |
| `toAtprotoLabels(items)` / `toNostrLabels(items)` | Unsigned AT Protocol labels / Nostr NIP-32 events |
| `toSchemaOrg(items)` | schema.org `Review` JSON-LD |

The CLI calls the same functions for `verify` and `convert`. TypeScript types
for both npm packages are in [`bindings/trustgraph.d.ts`](../bindings/trustgraph.d.ts);
the WebAssembly web build adds its initializers (`init`, `initSync`) in
[`bindings/trustgraph-wasm.d.ts`](../bindings/trustgraph-wasm.d.ts).
[`tests/js/exports.mjs`](../tests/js/exports.mjs) fails when a build's exports
and the declared functions differ.
A single smoke test ([`tests/js/smoke.mjs`](../tests/js/smoke.mjs)) runs against
the native addon, the WebAssembly Node build and the WebAssembly web build, so
the packages are proven to behave identically.

Both packages check arguments before converting them. A JSON argument nested
more than 128 levels deep throws `<argument>: input nested too deeply`, and one
that contains itself throws `<argument>: cyclic input`. An array whose
`length` is over 10,000,000 (a proxy can report up to 2^32-1) throws
`<argument>: input array longer than 10000000 items` before any element is
read. A JavaScript exception thrown while an argument is read (a revoked
proxy, a throwing proxy trap or getter) is caught, and both builds throw
`<argument>: cannot read <pointer>` (the JSON Pointer of the value, or `the
input` for the argument itself), never the exception. After any of these
errors the module or process stays usable. Both builds read arrays by index,
as `JSON.stringify` does, never through `Symbol.iterator`, and both read a
Proxy-wrapped array as an array, as `Array.isArray` does. A number that is a
safe integer (up to 2^53-1 in size) reads as an integer, any other number as
a float. A `Date`, `Map` or
`Set` (or a subclass, or one from another realm such as `vm.runInNewContext`)
throws `<argument>: a Date at <pointer> is not valid JSON` rather than reading
as `{}`; a Proxy wrapping a Date, Map or Set from another realm still reads as
an object, as a proxy has no internal slot to check. An options object with an
unknown field throws `options: unknown field <name>`. JSON text the core parses
(a `vc+jwt` token's header and payload, a feed's `atoms.ndjson` lines, a
`did:webvh` `didLog` and `didWitness` for `resolveDidWebvh` and `verifyWith`)
with the same key twice in one object fails with ``duplicate key `<name>` ``
(a name over 100 characters cut to its first 100 and `…`), as the CLI's
input does. A non-string where
a string is expected throws an error with `code: "StringExpected"` (in the
WebAssembly build, a `TypeError` naming the function and argument), and
`keypairFromSeed` takes only a `Uint8Array` (`code: "InvalidArg"`
otherwise).

A string over 16 MiB (16,777,216 UTF-8 bytes, `api::MAX_STRING_BYTES`) throws
`<function>: <argument>: string longer than 16777216 bytes` as an argument,
or `<argument>: string longer than 16777216 bytes at <pointer>` inside a JSON
argument (an atom's `content`, say). Both builds check each string as they
read it, after it has been copied in (into wasm memory, in the WebAssembly
build), so the cap bounds the work done on it, not that copy.

Every error either package throws has a stable `code`, the same in both for
the same input, beside the same message. For an error from the core it is
the variant's name (`trustgraph_core::Error::code`: `InvalidAtom`,
`InvalidKey`, `Json`, …); the binding's own input checks use `InvalidInput`
(not JSON, too deep, cyclic, unreadable, missing) and `InputTooLarge` (the
array and string caps). `ErrorCode` in
[`bindings/trustgraph.d.ts`](../bindings/trustgraph.d.ts) lists them all.

## Where each build fits

| Need | Use | Why |
|---|---|---|
| Trust scores inside live, reactive queries (e.g. a Convex query, so the UI updates on its own) | **WebAssembly** | Native addons can't run in Convex's default runtime; WebAssembly can, and is deterministic |
| Browsers, Cloudflare Workers, Deno | **WebAssembly** | Runs anywhere WebAssembly runs; 560 KiB (231 KiB gzipped) |
| Heavy batch work: full-graph recomputes, crawling, mass verification | **Native** in a Node process or Convex Node action, or the **CLI** outside Convex writing results back over HTTP | Faster than WebAssembly (up to 3–4× on verification); more memory headroom |
| People, scripts and other projects | **CLI** | No JavaScript or Convex involved |

### Convex specifics

- **Default runtime** (queries, mutations): use `@trustgraph/trustgraph-wasm`.
  Initialize it from the `.wasm` bytes with `initSync({ module })`; the web
  build never needs `fetch`.
- **Node runtime** (`"use node"` actions only): use `@trustgraph/trustgraph`
  and list it in `node.externalPackages` in `convex.json`, as CoreNexus does
  for `@resvg/resvg-js`. Convex then installs the matching Linux binary at
  deploy time, so the package must be on npm.
- **Don't** shell out to the `trust` binary from an action; use a library
  binding.
- For speed, verify credentials once when they are written, store the atoms,
  and pass plain atoms to `lens` in queries.
- In a browser, run large `lens` jobs in a Web Worker: the call is
  synchronous, and 20,000 items took about 1.8 s on the main thread (#77).

## Measured performance

From [`tests/js/bench.mjs`](../tests/js/bench.mjs) in a Linux x86-64 cloud
container with Node 24 (the current LTS), on a synthetic graph with a topic
filter, averaged over two runs. CI prints the same benchmark on every run:

| | WebAssembly | Native |
|---|---|---|
| Module load | 4.5 ms | 2.7 ms |
| `lens`, 1,000 atoms | 8.3 ms | 3.5 ms |
| `lens`, 10,000 atoms | 51 ms | 35 ms |
| `lens`, 100,000 atoms | 0.54 s | 0.43 s |
| `verify`, one credential | 0.26 ms | 0.07 ms |
| Package size | 560 KiB wasm (231 KiB gzipped) | 1.2 MB (Linux x64) |

Against Convex's limits for queries and mutations (1 s, 64 MiB, 32 MiB
bundle): graphs up to tens of thousands of atoms fit comfortably. Beyond about
100,000 atoms per query, precompute with the native build and store
**rollups** (the lens as atoms), then read those in queries. Verifying
signatures in bulk inside a query is the expensive part; do it on write.

CI fails if the wasm grows past 1 MiB.

## Node versions

The policy is in `docs/DEVELOPMENT.md`, "Node versions". In short:

- **The floor is Node 22**, the oldest release line still maintained, so the
  packages work in every Convex Node runtime still receiving updates. The
  `engines` fields of both packages say `>= 22`, and CI tests 22.0.0
  (`.node-floor`). The root `package.json` (the contributor toolchain) says
  what the locked dev dependencies need, `^22.20 || ^24.12 || >=25`.
- **CI** runs the suites on the latest LTS (`.nvmrc` says `lts/*`, so CI
  moves to the next LTS when it is promoted) and the smoke tests on the
  floor release, on every OS the native addon is tested on.

## Building

```sh
# CLI
cargo install --path crates/trustgraph-cli

# JavaScript tooling (pnpm workspace, from the repo root)
pnpm install

# WebAssembly package → target/npm/trustgraph-wasm (web/ + node/ builds)
rustup target add wasm32-unknown-unknown
# Without wasm-bindgen, the build script stops and prints this line with the version.
cargo install wasm-bindgen-cli --version "$(scripts/wasm-bindgen-version.sh)"
scripts/build-wasm-package.sh

# Native package for this machine → crates/trustgraph-node
pnpm run build:node && pnpm run test:node
```

The native package uses napi-rs's per-platform layout (one small npm package
per OS/CPU, installed as optional dependencies, chosen by napi-rs's generated
loader, `binding.js`), the same pattern as `@resvg/resvg-js`. The tracked
entry point, `index.js`, re-exports exactly the functions in
`bindings/trustgraph.d.ts`. Targets are listed in
[`crates/trustgraph-node/package.json`](../crates/trustgraph-node/package.json).
CI builds and tests it on Linux, macOS and Windows (Windows is
experimental: built and tested in CI, not tried by hand). Releases build all eight
targets and publish both npm packages from `.github/workflows/npm.yml`; see
[releasing](releasing.md).

## Open items

1. **Publishing.** Convex's `externalPackages` installs from npm at deploy
   time, so `@trustgraph/trustgraph` must be published. Decide whether the
   `@trustgraph` scope is public; if it must be private, first test that Convex
   can install from a private registry. The napi-rs cross-compile and publish
   matrix is in place ([releasing](releasing.md)); it publishes publicly.
2. **A real Convex spike.** The numbers above come from Node. Before relying on
   it, deploy a small query that imports `@trustgraph/trustgraph-wasm` and
   runs `lens`, and confirm the bundle size and cold-start time in Convex
   itself.
