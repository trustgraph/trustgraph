# trust CLI: UX status per rule (clig-ux U1–U23)

The factory's clig-ux checklist (`clig-ux/references/checklist.md`), with
trust's examples and a **trust today** column: the state at
trustgraph-rust-cli `6c824a0`. Rule IDs and pass criteria are owned by the
factory; this file owns trust's status and examples. Update it when a status
changes.

## Streams and exit codes

| ID | Rule | How | trust today |
|---|---|---|---|
| U1 | stdout carries only data: JSON/NDJSON, or bare values such as `trust id`'s `Qm…` lines. Messages, warnings and progress go to stderr | transcript, judge | PASS |
| U2 | An error is one `error: <what happened>` line on stderr (the anyhow chain `{err:#}`), plus clap's usage for usage errors. No panics, backtraces, `ERR`/`WARN` log prefixes or color | mech (bad input), transcript | PASS |
| U3 | Exit 0 = success; 1 = runtime failure or a negative verdict (`trust verify` found invalid credentials); 2 = usage error (clap). Broken pipe (`trust query \| head -1`) exits 0 silently | mech (usage), transcript | PASS |
| U4 | On failure, stdout holds no garbage or half-written lines. It's either empty or complete NDJSON records for items that really succeeded | mech (empty and invalid input), transcript | PASS for parse errors. `trust add` prints item 1's result, then fails on item 2 (see U22) |

## Help and discoverability

| ID | Rule | How | trust today |
|---|---|---|---|
| U5 | Every command and subcommand has a one-line about, without a trailing period | mech | PASS |
| U6 | Every argument and flag has help text; defaults are shown (`[default: …]`) | mech (help exists), judge (defaults) | PASS |
| U7 | Root `--help` ends with an `Examples:` block of real pipelines. A new workflow adds an example line | mech (block exists), judge (coverage) | PASS |
| U8 | `-h`/`--help` work on every command, exit 0 and print to stdout. `--version` prints `trust X.Y.Z` | mech | PASS |
| U9 | Errors are actionable: what failed, why, and the next step. Example: "no key named `x`; create one with `trust key new x`" | judge | PASS on key errors. Check new errors |
| U10 | Typos get a suggestion and are never auto-run (clap: "tip: a similar subcommand exists: 'lens'") | transcript | PASS |

## Flags and arguments

| ID | Rule | How | trust today |
|---|---|---|---|
| U11 | Every flag has a long form in kebab-case (`--signed-only`, `--content-prefix`) | mech | PASS |
| U12 | Short flags are reserved for the most common flags, and never take on a conventional short's meaning in new code | judge | Deviation: in `trust atom`, `-v` means `--value`. Acceptable while there is no `--verbose`; never add `-v` for verbosity |
| U13 | No secrets in flag values or env vars. Secrets come from stdin or a `--*-file`; secret output only on explicit request; key files `0600` | mech (name heuristic), judge | PASS: `key import` reads stdin, and `key export` is explicit |
| U14 | Commands that read input take `FILE` or stdin, with `-` meaning stdin, and the help says so. They accept one JSON document, NDJSON, or concatenated JSON | mech (help mentions `-`), transcript | PASS |
| U15 | Never hang waiting on a terminal: if input is expected and stdin is a TTY, fail with a hint | judge (needs a pty) | PASS: "expected JSON on stdin; pipe some in, or pass a file name" |
| U16 | Flags beat env, and env beats defaults (`--home` > `TRUST_HOME`, `--key` > `TRUST_KEY`). Env names appear in `--help` | transcript | PASS |

## Output

| ID | Rule | How | trust today |
|---|---|---|---|
| U17 | JSON is the default (and always the default when stdout isn't a TTY): compact, one object per line. Global `--pretty` is for humans. Field names are a contract: adding is fine, renaming or removing is a spec change | transcript, judge | PASS. Roadmap phase 4 adds `--format table` for TTYs; JSON must stay the piped default |
| U18 | No color or ANSI escapes when `NO_COLOR` is set, `TERM=dumb`, or the stream isn't a TTY | mech (help output) | PASS: trust emits no color |
| U19 | Composable: where it makes sense, one command's output is valid input to the next (`atom --sign \| add`, `lens --rollup \| sign \| add`, `query --full \| jq`) | transcript (dogfood), judge | Mostly. `query --full` records are rejected by `trust add` (`unknown field id`), so sharing needs `jq -c .credential` |
| U20 | Empty results print nothing and exit 0, so pipes work. A human-facing hint, if any, goes to stderr and only when stderr is a TTY | transcript, judge | Partial: `lens`/`query` with no matches print nothing and exit 0, with no hint. Possible friction for new users |

## Safety and state

| ID | Rule | How | trust today |
|---|---|---|---|
| U21 | Overwriting or destructive operations need an explicit flag (`--force`) and fail without it, naming the flag | transcript | PASS: "key `default` already exists (use --force to replace it)" |
| U22 | Validate all input before changing state, or document per-item semantics | transcript (dogfood) | **FAIL**: `trust add` with a forged item 2 of 3 stores item 1, then exits 1 (partial store, undocumented) |
| U23 | Names are consistent: lowercase kebab-case commands, noun groups with verb subcommands (`key new`), and the same terms (atom, credential, lens, store, rollup) in help, errors and README | mech (kebab), judge (terms) | PASS |

