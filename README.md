# ŦRUSŦ GRΔPH

[![CI](https://github.com/trustgraph/trustgraph/actions/workflows/ci.yml/badge.svg)](https://github.com/trustgraph/trustgraph/actions/workflows/ci.yml)
[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)

The [Trust Graph](https://trustgraph.net) monorepo: the protocol's reference
implementation and every project built on it. Trust Graph is an open protocol
for sourcing and rendering trust relationships.

To try it, see [Install](#install).

Everything rests on one pure Rust core, shipped as a command line tool
(`trust`), a WebAssembly package and a native Node.js module. See
[what's in this repo](#whats-in-this-repo).

- **Trust Atoms.** Every rating, vouch or review is one small statement:
  *source* trusts *target*, about *content*, this much (`-1` to `1`).
- **Self-sovereign.** You sign with your own key: a `did:key`, or a
  [`did:webvh`](docs/identity.md) on your own domain if you want to rotate keys
  or sign as an organization. Signed
  atoms are standard [W3C Verifiable Credentials 2.0](https://www.w3.org/TR/vc-data-model-2.0/)
  using the [`eddsa-jcs-2022`](https://www.w3.org/TR/vc-di-eddsa/) cryptosuite,
  so any VC library can verify them.
- **Agent-centric.** There is no global score. You see the world through your
  **Agent Lens**: your own ratings, plus those of the people you trust, cascading
  outward with decreasing weight (the **Trust Cascade**).
- **Unix-friendly.** JSON in, JSON out, one item per line. Commands pipe into
  each other and into `jq`.
- **Offline.** Nothing needs a server or a network connection (only verifying
  `did:web`/`did:webvh` signers fetches their DID once, and caches it). To
  share, publish your atoms as static files on any web host and follow other
  people's (see [Sharing](#sharing)).
- **Runs everywhere.** The same core runs on the command line, in browsers,
  Cloudflare Workers, Deno, Node, and inside reactive database queries such as
  Convex's. See [architecture](docs/architecture.md).

> Status: early but solid. The **v1 data format is locked**: see the
> [protocol](docs/protocol.md). The tools and APIs may still change before 1.0;
> see the [roadmap](docs/plan/README.md).

## Install

There is no release yet. Until the first one, build from source (needs
[Rust](https://rustup.rs) 1.85 or newer). Each route below says whether it
works today.

```sh
curl -fsSL https://raw.githubusercontent.com/trustgraph/trustgraph/refs/heads/main/install.sh | sh
```

**Install script: live once the code lands on `main`.** The code is on the
`next` branch today, and this URL reads `main`, so it works once `next` merges
into `main` ([#46](https://github.com/trustgraph/trustgraph/pull/46)). The
script puts `trust` in `~/.local/bin` (set `TRUST_INSTALL_DIR` to change it).
It tries the installer from the latest
[release](https://github.com/trustgraph/trustgraph/releases); with no release,
or none for your platform, it builds from source with cargo. With a release,
the installer picks the prebuilt binary for your platform, checks its SHA-256
and adds `~/.local/bin` to your PATH (`| sh -s -- --no-modify-path` skips
that). [Read the script](install.sh) before you run it if you like.

**Prebuilt binaries: pending the first release.** Linux (glibc or musl) and
macOS, on x86_64 or Arm, on the
[release page](https://github.com/trustgraph/trustgraph/releases).

**Windows: experimental.** Releases are set up to include a Windows binary and
a PowerShell installer (`trustgraph-cli-installer.ps1`): built and tested in
CI, not tried by hand, and none has been published yet. If you try one, please
[tell us how it went](https://github.com/trustgraph/trustgraph/issues).

With cargo:

```sh
cargo install --path crates/trustgraph-cli   # from a checkout: live
cargo install --git https://github.com/trustgraph/trustgraph trustgraph-cli   # latest main: live once #46 merges
cargo install trustgraph-cli                 # from crates.io: pending the first release
```

**JavaScript packages: pending the first release.** On npm they will be
`@trustgraph/trustgraph-wasm` (WebAssembly) and `@trustgraph/trustgraph`
(native, prebuilt for Linux and macOS, plus Windows builds that are
experimental: built and tested in CI, not tried by hand):
`pnpm add @trustgraph/trustgraph-wasm`. To build them locally today, see
[architecture](docs/architecture.md#building).

Releases are cut as described in [docs/releasing.md](docs/releasing.md).

## Quick start

```sh
# Create your identity.
trust key new
# {"name":"default","did":"did:key:z6Mk…"}

# Rate something: sign it and store it. In a terminal, plain `trust rate`
# asks for each answer instead.
trust rate --target https://sushi.example --content sushi --value 0.9

# Name a friend, then vouch for their taste in sushi (4 out of 5).
trust contact add bob did:key:z6MkFriend…
trust rate --target @bob --content sushi --value 4/5

# Bring in signed atoms from others (they are verified on the way in).
trust add friends-atoms.ndjson

# What does the sushi world look like from where you stand?
trust lens --topic sushi
# {"target":"https://sushi.example","score":0.9,"confidence":1.0,"hops":1,"raters":1}
# {"target":"did:key:z6MkFriend…","score":0.8,"confidence":1.0,"hops":1,"raters":1}
# {"target":"https://other-sushi.example","score":0.75,"confidence":0.4,"hops":2,"raters":1}

# Why? Show who rated what, and how much trust each hop passed along.
trust lens --topic sushi --explain --format table
# TARGET                       SCORE  CONFIDENCE  HOPS  RATERS
# https://sushi.example        0.9    1           1     1
#   <- you rated 0.9, counts 1: you =(0.9)=> https://sushi.example [1]
# @bob                         0.8    1           1     1
#   <- you rated 0.8, counts 1: you =(0.8)=> @bob [1]
# https://other-sushi.example  0.75   0.4         2     1
#   <- @bob rated 0.75, counts 0.4: you =(0.8)=> @bob [0.8] =(0.75)=> https://other-sushi.example [0.4]
#
# `=(v)=>` is a rating of v; `[w]` is how much trust is left after that hop.

# Only the places you'd recommend, drawn as a graph.
trust lens --topic sushi --min-value 0.5 --format dot | dot -Tsvg > sushi.svg

# Cache your lens as signed "rollup" atoms that others can build on.
trust lens --topic sushi --rollup | trust sign | trust add
```

`trust atom … --sign | trust add` does the same as `trust rate`, one step
at a time, for scripts that want the pieces.

## Commands

| Command | What it does |
|---|---|
| `trust key new\|list\|show\|export\|import` | Manage identities (Ed25519, `did:key`) |
| `trust rate [-t TARGET] [-v VALUE] [-c CONTENT] [--yes] [--no-add]` | Rate something: create, sign and store an atom. Asks for anything missing when run in a terminal; otherwise `-t` and `-v` are required |
| `trust contact add NAME DID\|list\|rm NAME` | Name the people you rate, then write `@NAME` instead of their DID |
| `trust atom -t TARGET [-v VALUE] [-c CONTENT] [--replaces ID] [--sign]` | Create a Trust Atom. `VALUE` is `-1..=1` or `RATING/BEST` such as `4/5` |
| `trust sign [FILE]` | Sign atoms as Verifiable Credentials |
| `trust verify [FILE]` | Verify credentials. Exits 1 if any are invalid. `did:web`/`did:webvh` issuers are fetched over HTTPS and cached (`--offline` to never fetch) |
| `trust id [--credential] [FILE]` | Print atom IDs, or credential IDs (CIDv1, `bafkrei…`) |
| `trust convert --to FORMAT [--from FORMAT] [FILE]` | Convert between formats, including [IETF reputons](#reputons) and [others](#other-formats) |
| `trust add [FILE]` | Add atoms or signed credentials to the local store. All or nothing: every item is verified first, and on any failure nothing is stored, the error names the item, and it exits 1 |
| `trust query [--source] [--target] [--topic] [--signed-only] [--format]` | Search the local store. `--signed-only` verifies each stored credential again and skips, with a warning, any that fails |
| `trust lens [AGENT] [--topic] [--signed-only] [--depth] [--decay] [--min-value] [--max-value] [--explain] [--format] [--rollup]` | View the graph through an agent's lens (`--signed-only` as for `query`). A stored `replaces` counts only when its credential verifies (a `did:web` or `did:webvh` issuer from the DID cache only; nothing is fetched); otherwise it is ignored with a warning |
| `trust publish [--out DIR] [--well-known] [--as KEY]` | Write your signed atoms as a static feed. Each stored credential is verified first; if one fails, nothing is written |
| `trust follow URL\|DOMAIN\|PATH` | Follow a feed: fetch it, verify every atom, store them |
| `trust pull [FEED]` | Fetch what's new from the feeds you follow (or one feed) |
| `trust following [--format]` / `trust unfollow FEED` | List or stop following feeds |
| `trust did resolve DID` | Resolve a `did:key`, `did:web` or `did:webvh` to its DID document |
| `trust did webvh create --domain D [--path P]` / `rotate` | Sign as a `did:webvh` on your domain, and rotate its key ([identity](docs/identity.md)) |
| `trust did web create --domain D` / `trust did show [NAME]` | Sign as a `did:web`; show which DID a key signs as |
| `trust did forget DID` | Drop a DID from the DID cache, so it is fetched again ([identity](docs/identity.md)) |
| `trust info` | Show where keys and data live |
| `trust completions SHELL` | Shell completions |

Input is read from `FILE` or stdin and may be a single JSON document, NDJSON,
or concatenated JSON (or `vc+jwt` tokens, one per line); a leading UTF-8 byte
order mark, as Windows editors and PowerShell write, is ignored. So is one at
the start of a secret piped to `trust key import`, of a feed's `index.json`
or a fetched `did.json`, or of a key, identity, `contacts.json` or
`following.json` file in the `trust` home (but not of a feed's `atoms.ndjson`, whose digest covers its exact
bytes). An object with
the same key twice, at any depth, is an error: in input, in a `vc+jwt` token's
header and payload, in the feeds, store and DID documents and logs that
`trust` reads, and in its key, identity and contacts files. An atom must be a JSON object. Add `--pretty` to any command for readable output. Keys,
contacts and the store live in the platform data directory, or in
`$TRUST_HOME`. On Unix, `contacts.json`, `following.json` and the store
(`atoms.ndjson`) are refused, with an error naming the file, when another user
owns them, or when others can write them (group- or world-writable: `chmod
go-w` them); in a shared `--home`, they could have chosen what is in them. So
is any of them that is not a regular file, or that has another hard link
(another user's link to a file of yours passes the owner check: move it
aside): `trust` never waits on a FIFO there, and follows no symbolic link
there, for a read or for the store's append. Every command that uses the home
first refuses one that others could rename or replace: a home others can
write, or one under a directory that another user (not root) owns, or that is
world-writable and not sticky (`/tmp`, which is sticky, is fine, and so is a
group-writable directory of yours, such as a umask of `002` makes). Symbolic
links on the home's path are followed one at a time, and the same rule holds
for each directory one sits in; a link in a sticky world-writable directory
must be yours or that directory's owner's, as its owner could make it again
to name another directory. On macOS, a home on a volume that ignores
ownership ("Ignore ownership on this volume", common on external drives) is
refused too, and so is a home with any directory on its path on such a
volume: every user reads every file there as their own.
`trust` makes the store, `contacts.json`, `following.json`, the DID cache, its
keys and identities, and its directories there without group or world write,
whatever the umask. A home an older `trust` made with a umask of `002` is
refused one path at a time: run `chmod -R go-w` on the home once.
These checks read the owner and mode bits only. On macOS (interim, until #439
lands), an access control list on the home or a file in it is not checked
and can let others read or change it: `ls -le` shows one, and `chmod -R -N`
on the home clears them ([identity](docs/identity.md#files-in-the-trust-home)).
`$TRUST_KEY` selects the key. Several `trust add` runs can
write to the store at once: each holds `atoms.ndjson.lock` while it appends,
so an atom is stored once. A run's new atoms go in as one append: if the
write fails (a full disk), none of them stay stored. If a crashed run leaves
that file behind, `trust add` says so after 10 seconds and names the process
id written in it; delete the file when that process is no longer running (see
[the store lock](docs/cli.md#the-store-lock)).

**Output formats.** Output is JSON (one object per line) unless you ask for
something else, whether or not it goes to a terminal, so pipes and scripts
never change behaviour. `trust lens`, `trust query`, `trust contact list` and
`trust following` take `--format table` for an aligned table. `trust lens` also takes
`--format dot` (Graphviz) and `--format mermaid` to draw your lens: you, the
agents along each path of trust, and every rated target, with each edge
labelled with its rating (and the topic). Distrust is drawn dashed.

**Contacts.** Wherever `trust` expects an identifier (`--target`,
`--source`, the lens `AGENT`, query filters), `@NAME` means the contact
`NAME`, and is an error if there is no such contact. A bare `NAME` is also
replaced when a contact by that name exists, and is used as is otherwise.
Contact names (like key names) are 1 to 64 letters, digits, `-` and `_`,
and may not start with `-`, so DIDs, URLs and anything else with a `:`
or `/` are never replaced, and no name reads as a flag. Contacts are kept in
`contacts.json` in the `trust` home; atoms always hold the full identifier.
A name in that file that breaks the length or character rule (copied in by
hand) gets a warning, is named only by `@NAME`, and never stands for its DID
in a table. A name an older `trust` saved with a leading `-` gets no warning;
remove it by deleting it from `contacts.json`.
Contacts name people, not feeds: `trust follow` and `trust pull` take a
feed's URL, domain or path, never `@NAME`. `trust following --format table`
shows each feed's owner by contact name. Tables print control and
bidirectional characters escaped (`\u{202e}`), as text from a feed must not
reorder or rewrite the terminal; JSON output is unchanged.

### Flags and environment

`--home`, `--pretty` and `--offline` work with every command. Each has an
environment variable where it makes sense: `TRUST_HOME`, `TRUST_OFFLINE=true`,
and `TRUST_KEY` for `--key`; a flag always wins over its variable.
[docs/cli.md](docs/cli.md) lists every flag of every command, and every
variable `trust` reads.

## Sharing

Share your ratings by publishing them as a **feed**: two static files
(`index.json`, signed by you, and `atoms.ndjson`, your signed atoms) that any
web host can serve. Followers verify every signature before storing
anything, so the host doesn't need to be trusted. Details in
[docs/feeds.md](docs/feeds.md).

With GitHub Pages, in a repository called `trust`:

```sh
# Alice: publish, then push. The feed is at https://alice.github.io/trust/
trust publish --out docs
git add docs && git commit -m "Update my trust feed" && git push
# (once: Settings → Pages → Deploy from a branch → main, /docs)

# Bob: follow Alice, and check for updates whenever you like.
trust follow https://alice.github.io/trust/
trust pull
trust lens --topic sushi     # Alice's ratings now count, as far as Bob trusts her
```

With your own domain, publish to the site root with `--well-known`, and
people can follow the bare domain:

```sh
trust publish --out site --well-known    # site/.well-known/trust/{index.json,atoms.ndjson}
trust follow alice.example               # → https://alice.example/.well-known/trust/index.json
```

Pulls are cheap: `trust` remembers each feed's `ETag`, so an unchanged feed
costs one `304 Not Modified`. It also pins each feed's owner and refuses to
go back to an older copy. A local directory or `file://` URL works in place
of a URL, which is handy for testing or for sharing over a synced folder.

To publish as your domain rather than as a `did:key`, give the key a
`did:webvh` (or `did:web`) identity first; the feed is then that DID's, and
survives key rotation ([identity](docs/identity.md#publishing-a-feed-as-a-didweb-or-didwebvh)).

### Other formats

`trust convert` reads and writes formats other systems understand. Exports
start from the current atoms (signed ones verified, superseded ones left
out); each format's mapping and its sources are in [`docs/formats/`](docs/formats).

| `--to` | `--from` | Format |
|---|---|---|
| `atom`, `credential`, `canonical` | `atom` | Trust Graph itself |
| `reputon` | `reputon` | [IETF reputons (RFC 7071)](#reputons) |
| `vc-jwt` | `vc-jwt` | [`application/vc+jwt`](docs/formats/vc-jwt.md) (W3C VC-JOSE-COSE, `alg: Ed25519`): signed with `--key` (as its `did:web` or `did:webvh` identity, if it has one), verified strictly; `trust verify` checks them too, resolving `did:web` and `did:webvh` issuers |
| `caip-261` | `caip-261` | [CAIP-261 `PeerTrustCredential`](docs/formats/caip-261.md), one per source and target |
| `ijv-csv` | | [OpenRank / EigenTrust `i,j,v` CSV](docs/formats/ijv-csv.md) (`--topic`, `--negative drop\|keep`) |
| `atproto-label`, `nostr-label` | | [AT Protocol labels and Nostr NIP-32 events](docs/formats/labels.md), unsigned |
| `schema-org` | | [schema.org `Review` JSON-LD](docs/formats/schema-org.md), for web pages |

## Data model

The v1 format is specified in [`docs/protocol.md`](docs/protocol.md), with a
[JSON-LD context](schema/v1/context.jsonld), [vocabulary](schema/v1/index.html),
[JSON Schemas](schema) and [golden test vectors](test-vectors). A Trust Atom:

```json
{
  "source": "did:key:z6MkhaXgBZDvotDkL5257faiztiGiC2QtKLGpbnnEGta2doK",
  "target": "https://sushi.example",
  "content": "sushi",
  "value": "0.9",
  "timestamp": "2026-10-05T12:00:00Z",
  "extra": { "lang": "en" }
}
```

- Only `source` and `target` are required, and both are absolute URIs (a
  DID, an `https:` URL, a `urn:`, …).
- `value` is an exact decimal in `-1..=1` (negative is distrust), rounded to
  nine decimal places. It is written as a string so it hashes identically
  everywhere; numbers are accepted on input.
- `replaces` (optional) withdraws an earlier credential of yours, by its
  credential ID. Otherwise, for one source, target and content, the latest
  timestamp wins.
- `extra` holds your own string fields.

Signed, an atom becomes a [W3C Verifiable Credential 2.0](https://www.w3.org/TR/vc-data-model-2.0/):
`source` is the `issuer`, `target` the `credentialSubject.id`, and
`timestamp` the `validFrom`. Its `@context` is
`["https://www.w3.org/ns/credentials/v2", "https://trustgraph.net/ns/v1"]`,
and every term is defined, so JSON-LD tools in safe mode accept it.
Verification checks the signature, that the issuer is the key that signed
it, and the strict v1 profile. CI proves that Digital Bazaar's
`@digitalbazaar/vc` verifies our credentials and that we verify theirs.

IDs are [CIDv1](https://dasl.ing/cid.html) (`bafkrei…`), the same as IPFS
gives for the same bytes. The **atom ID** names the statement however it is
signed; the **credential ID** names one exact signed credential. Older
`Qm…` IDs are still accepted everywhere, including in an existing store.

### Reputons

`trust convert --to reputon` exports atoms (or credentials, or lens
rollups) as one IETF reputation response, `application/reputon+json`
([RFC 7071](https://www.rfc-editor.org/rfc/rfc7071)), so existing reputation
systems can read them. `--from reputon` imports them again.

```sh
trust atom -t https://sushi.example -c sushi -v 0.9 | trust convert --to reputon
# {"application":"trustgraph","reputons":[{"rater":"did:key:z6Mk…","assertion":"sushi","rated":"https://sushi.example","rating":0.95,"generated":1791201600}]}
trust lens --topic sushi --rollup | trust convert --to reputon   # adds confidence and sample-size
trust convert --from reputon ratings.json | trust add
```

The source is the `rater`, the target is `rated`, the content is the
`assertion` (`trust` if there is none), and the value maps linearly onto the
`0..1` rating: `rating = (value + 1) / 2`. Round trips are lossless apart from
a few documented edge cases. See [docs/formats/reputon.md](docs/formats/reputon.md).

### How the lens works

From the agent's point of view (weight 1), trust flows along *positive*
ratings. Each hop multiplies by the rating, and each hop after the first also
multiplies by `--decay` (default 0.5). A target's score is the agent's own
rating if there is one. Otherwise it is the average of the ratings by agents
the agent can reach, weighted by how much the agent trusts each of them.
Distrust is shown but never passed along. With `--topic`, only trust about
that topic is followed. Details are in [`graph.rs`](crates/trustgraph-core/src/graph.rs).

`--min-value` and `--max-value` keep only results whose score is in range;
they never change how trust flows. `--explain` adds a `via` list to each
result: every rating that went into its score (`rater`, `value`, and
`weight`, how much it counted), with the strongest `path` of trust to that
rater. Each hop in the path gives the rating (`value`) and the trust left
after it (`weight`), so you can see trust fall off hop by hop.

## Library

### Rust

The protocol lives in [`trustgraph-core`](crates/trustgraph-core). It does no
I/O at all: you pass in data, seeds and timestamps, and get data back. The
optional `random` feature can generate keys for you.

```rust
use trustgraph_core::{credential, Keypair, LensOptions, TrustAtom, TrustGraph};

fn main() -> Result<(), trustgraph_core::Error> {
    let alice = Keypair::from_seed(&[7; 32]); // or Keypair::generate() with the `random` feature
    let atom = TrustAtom::new(alice.did().to_string(), "https://sushi.example")
        .with_content("sushi")
        .with_value("0.9".parse()?)
        .with_timestamp("2026-01-01T00:00:00Z".parse().unwrap());
    let signed = credential::sign_atom(&atom, &alice, "2026-01-01T00:00:00Z".parse().unwrap())?;
    assert_eq!(credential::verify_atom(&signed)?, atom);

    let graph: TrustGraph = [atom].iter().collect();
    let view = graph.lens(alice.did().as_str(), &LensOptions::default());
    assert_eq!(view[0].target, "https://sushi.example");
    Ok(())
}
```

### JavaScript and TypeScript

Both npm packages have the same API ([types](bindings/trustgraph.d.ts)). In a
browser, the WebAssembly package loads its `.wasm` first with `await init()`;
Node and the native package need no init. The web build exports both
initializers, `init` (the default export) and `initSync`, typed in
[`bindings/trustgraph-wasm.d.ts`](bindings/trustgraph-wasm.d.ts). Bundler and
plain-ESM setups:
[the wasm quickstart](crates/trustgraph-wasm/README.md#browser-quickstart).

```ts
import init, * as tg from "@trustgraph/trustgraph-wasm";
await init(); // browsers; Node and the native "@trustgraph/trustgraph" (import * as tg) need none

const me = tg.generateKeypair(); // or tg.keypairFromSeed(yourOwn32Bytes)
const credential = tg.signAtom(
  { source: me.did, target: "https://sushi.example", content: "sushi", value: 0.9 },
  me.secretKeyMultibase,
  new Date().toISOString(),
);
tg.verify(credential); // { valid: true, id: "bafkrei…", credentialId: "bafkrei…", issuer: "did:key:…", atom: {…} }
tg.lens([credential /* , …everyone else's atoms */], me.did, { topic: "sushi" });
tg.lens([credential], me.did, { minValue: 0.5, explain: true }); // entries gain `via`
tg.renderLens([credential], me.did, "mermaid", { topic: "sushi" }); // or "dot"
```

## What's in this repo

| Path | Language | What it is |
|---|---|---|
| [`crates/trustgraph-core`](crates/trustgraph-core) | Rust | The protocol: atoms, values, IDs, keys, credentials, lens, and the shared `api`. No I/O |
| [`crates/trustgraph-cli`](crates/trustgraph-cli) | Rust | The `trust` binary: files, stdin/stdout, keystore, local store, OS randomness |
| [`crates/trustgraph-wasm`](crates/trustgraph-wasm) | Rust → npm | `@trustgraph/trustgraph-wasm` (wasm-bindgen) |
| [`crates/trustgraph-node`](crates/trustgraph-node) | Rust → npm | `@trustgraph/trustgraph` (napi-rs) |
| [`bindings/`](bindings) | TypeScript | Types shared by both npm packages |
| [`tests/js/`](tests/js) | JavaScript | One smoke test run against every JavaScript build, an interop test against Digital Bazaar's VC libraries, and a benchmark |
| [`schema/`](schema) | JSON-LD, JSON Schema | The published [v1](schema/v1) context, vocabulary and schemas; [`legacy-2017/`](schema/legacy-2017), the 2017 `TrustClaim` context (historical) |
| [`test-vectors/`](test-vectors) | JSON | Golden atoms, credentials and IDs |
| [`scripts/`](scripts) | Shell | Core purity check, WebAssembly packaging |
| [`docs/`](docs) | | [Protocol](docs/protocol.md), [architecture](docs/architecture.md), [identity (DIDs)](docs/identity.md), [feeds](docs/feeds.md), [roadmap](docs/plan/README.md), [research](docs/research), and the [original protocol text](docs/protocol/README.md) (historical) |

New projects go in this repo:

- **Rust crates** go in `crates/<name>`. The Cargo workspace picks up
  `crates/*` automatically.
- **TypeScript packages** go in `packages/<name>`. The `packages/`
  directory is created when the first TypeScript package lands; the pnpm
  workspace already picks up `packages/*`.

### Languages: Rust first, TypeScript where it fits

- **Rust** for anything that implements the protocol: data formats,
  cryptography, scoring, storage, networking, and tools. Protocol logic lives
  in `trustgraph-core` and nowhere else.
- **TypeScript** where it is the natural fit: web front ends, Convex functions,
  browser extensions, glue code. TypeScript packages call the core through
  `@trustgraph/trustgraph-wasm` or `@trustgraph/trustgraph`. They never
  re-implement signing, IDs or scoring, so behaviour can't drift between
  languages.

## Development

```sh
# Rust (the commands in docs/agents/testing.md)
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked
cargo test --workspace --locked           # unit, property, end-to-end and doc tests
scripts/check-core-purity.sh              # the core must stay free of I/O

# JavaScript / TypeScript (pnpm workspace, from the repo root)
# Node 22.20+, 24.12+ or 25+ (root package.json engines; docs/DEVELOPMENT.md, "Node versions"): mise reads .tool-versions (newest installed 22.x; `mise install node@22` gets the current one), nvm reads .nvmrc (latest LTS)
pnpm install --frozen-lockfile && pnpm run build:node && pnpm run test:node   # native addon
scripts/build-wasm-package.sh             # WebAssembly package → target/npm/trustgraph-wasm
node tests/js/smoke.mjs target/npm/trustgraph-wasm/node/trustgraph_wasm.cjs
pnpm run typecheck
pnpm run typecheck:wasm                   # after the WebAssembly build
```

The signing code is checked against the W3C `eddsa-jcs-2022` test vectors
and the repo's own [golden vectors](test-vectors). After building the
WebAssembly package, `node tests/js/interop.mjs target/npm/trustgraph-wasm/node/trustgraph_wasm.cjs`
checks interoperability with Digital Bazaar's VC libraries.

## License

[Apache-2.0](LICENSE)
