# trust: transcripts and dogfooding (complements trycmd-transcript, dogfood-cli)

## trycmd setup in this repo

1. `trycmd = "1.2"` in `[workspace.dependencies]`, `trycmd.workspace = true`
   under `[dev-dependencies]` in `crates/trustgraph-cli/Cargo.toml`
   (label `needs-human-dep-review`).
2. Harness: `../templates/cli_transcripts.rs` → `crates/trustgraph-cli/tests/cli_transcripts.rs`.
   It sets `TRUST_HOME=home`, `TRUST_KEY=default`, `NO_COLOR=1`.
3. Cases: `../templates/cmd/` → `crates/trustgraph-cli/tests/cmd/`
   (`first-rating.md` with `first-rating.in/friend.json` and
   `first-rating.out/.keep`; `verify-tampered.toml` / `.stdin` / `.stdout`).

These passed against trustgraph-rust-cli `6c824a0` with trycmd 1.2.1, under
`cargo clippy --all-targets` with `-D warnings` and `cargo fmt --check`.

```sh
cargo test -p trustgraph-cli --test cli_transcripts
cargo test -p trustgraph-cli --test cli_transcripts -- cli_transcripts trycmd=first-rating
```

- Any case that writes state (`key new`, `add`) needs `<case>.out/.keep`, or
  `TRUST_HOME=home` lands in the source tree.
- Cases without a sandbox must be read-only: `verify`, `id`, `convert`, `--help`.
- Keep true pipelines (`trust lens --rollup | trust sign | trust add`) in
  assert_cmd: `tests/cli.rs`, the `Env::run(args, stdin)` helper.

## Wildcards for trust's identifiers

| Varies | Make it fixed | Or elide |
|---|---|---|
| atom timestamp | `--timestamp 2026-01-01T00:00:00Z` or `--no-timestamp` | `"timestamp":"[..]"` |
| proof time | `trust sign --created 2026-01-01T00:00:00Z` | `"created":"[..]"` |
| DID from `key new` | a fixture signed by a fixed DID | `did:key:z6Mk[..]` |
| content ID | fixed input gives a fixed `Qm…` | `Qm[..]` |
| proofValue | fixed key, input and `--created` | `"proofValue":"z[..]"` |
| paths (`trust info`) | n/a | `[ROOT]`, `[CWD]` |

Fixture identity to register in the harness:
`.insert_var("[FRIEND]", "did:key:z6MkiFx3YexsZgpWm4AZDVjNS5Zzh938m3qEdPApjE4VjMx1")`.
Vars apply to output only: write the literal DID in commands.

## Gotchas seen on trust

- `trust` refuses a TTY stdin; under trycmd stdin is never a TTY, so input
  commands without a `.stdin` file fail with `error: stdin: no input`, exit 1.
- `trust key new` prints a random DID. Sign fixtures with a fixed key outside
  the test, and commit only the signed credential, never a secret key.
- `trust` prints compact JSON in a fixed key order (serde_json
  `preserve_order`), so expected lines can be exact.
- insta redactions for a signed atom: `.issuer` → `[did]`,
  `.proof.verificationMethod` → `[did]#[key]`, `.proof.proofValue`,
  `.proof.created`.

## Dogfooding

```sh
cargo build -p trustgraph-cli
export PATH="$PWD/target/debug:$PATH"
export REC_BIN=trust REC_HOME_VAR=TRUST_HOME REC_UNSET=TRUST_KEY
source <dogfood-cli>/scripts/rec.sh "$PWD/target/dogfood/p1-new-user.md" "Persona 1: new user"
rec trust key new
rec_sh 'trust atom -t https://sushi.example -c sushi -v 0.9 --sign | trust add'
```

(`REC_HOME_VAR` puts `TRUST_HOME` at `$HOME/app` in the scratch dir; earlier
sessions used `$HOME/trust`. Either is fine.) A recorded session passed
unchanged as `tests/cmd/*.md` against `6c824a0`, apart from random DIDs and
timestamps, which you elide.

Personas: [personas.md](personas.md) (new user, vouching between friends,
importing friends' atoms and forgeries, scripting power user, key custodian).
