# Dogfooding Trust Graph: provenance and earned autonomy

The factory runs its own governance on Trust Graph:

1. **Every factory PR a human merges gets signed provenance.** A separate
   job, after the agent is done and long gone, signs a Trust Atom from the
   factory's `did:key` about the PR. The atom carries an in-toto style
   "agent run" statement about the merge commit. The agent never holds the
   key.
2. **Maintainers rate the factory** with their own signed Trust Atoms, one
   topic per task class (`factory:tests`, `factory:docs`, ...).
3. **`trust lens`, from a maintainer's point of view, gives an earned-autonomy
   score per class**, which maps to a rung of the autonomy ladder. Rungs are
   advisory: a human still moves them, and signing code is never automated.

The CLI facts below come from running `trust` 0.1.0 built from
[trustgraph@6c824a0](https://github.com/trustgraph/trustgraph/tree/6c824a07a7ea0ba827ab32686760c8d09c83eeb6)
on 2026-12-02.

## How it works

```mermaid
flowchart LR
  subgraph product["Product repo (e.g. trustgraph)"]
    A["Agent job<br/>(no signing key)"] -->|draft PR, label ai-generated| PR[PR]
    H["Maintainer"] -->|reviews + merges| PR
    PR -->|pull_request: closed, merged| C["factory-provenance.yml<br/>(caller)"]
  end
  subgraph reusable["harlantwood/factory/.github/workflows/provenance.yml@SHA"]
    G["gather<br/>read-only token<br/>gh pr view → statement.json"] --> S["sign<br/>FACTORY_TRUST_KEY, no write token<br/>trust sign → trust verify"]
    S --> P["publish<br/>pull-requests: write, no key<br/>gh pr comment"]
  end
  C --> G
  S -->|artifact| ART[(factory-provenance-pr-N)]
  P -->|comment with credential| PR
  H -->|"trust atom --target did:key:factory<br/>--content factory:class --sign"| R[(ratings/*.ndjson)]
  R --> SC["scripts/autonomy-score.py<br/>trust add + trust lens"] --> RUNG["score + rung per class"]
```

ASCII version:

```
agent job (no key) ──draft PR──▶ human merges ──pull_request:closed──▶ caller workflow
                                                                          │
              ┌──────────────── reusable provenance.yml @ pinned sha ─────┘
              ▼
   gather (read-only)  ──statement.json──▶  sign (key only here)  ──▶ publish (PR write)
   gh pr view --json                        trust sign / verify         gh pr comment
                                            artifact upload

maintainer ── trust atom --target <factory did> --content factory:<class> --sign ──▶ ratings/
ratings/ ── autonomy-score.py (trust verify, add, lens, query) ──▶ score + rung per class
```

Each job holds one power: `gather` can read the PR, `sign` can use the key,
`publish` can write a comment. No job checks out or runs product code. PR text
(title, body, commit messages) reaches the scripts only as JSON files, never
through `${{ }}` in a shell line.

## What gets signed

`trust` signs only Trust Atoms (`source`, `target`, `content`, `value`,
`timestamp`, `extra`). It rejects any other JSON (`trust sign` on an in-toto
statement: `not a Trust Atom: unknown field '_type'`), and every value in
`extra` must be a string (`invalid type: map, expected a string`). So the
factory signs **one credential that carries the statement inside it**:

| Atom field | Value |
|---|---|
| `source` | the factory's `did:key` (becomes the VC `issuer`) |
| `target` | the PR URL (becomes `credentialSubject.id`) |
| `content` | `factory:pr` |
| `value` | `1` |
| `extra.provenance` | the statement as canonical JSON text (sorted keys, no whitespace) |
| `extra.provenanceSha256` | sha256 of that text, to match it against `statement.json` in the artifact |
| `extra.mergeCommit`, `factoryRef`, `predicateType`, `taskClass` | copies for quick reading and querying |

`trust sign` makes it a W3C VC 2.0 with an `eddsa-jcs-2022` proof over the
whole document, `extra` included. Change one character of the embedded
statement and `trust verify` reports `{"valid":false,"error":"verification
failed: signature does not match the document"}` (tested in
`scripts/test/test_provenance.sh`).

### The agent-run statement (`agent-run/v0.1`)

An [in-toto Statement v1](https://github.com/in-toto/attestation/blob/main/spec/v1/statement.md)
whose subject is the merge commit. `scripts/provenance.py statement` builds
it from `gh pr view --json` output, standard library only.

| Predicate field | Source | Trust |
|---|---|---|
| `factory.repository`, `ref`, `did` | the caller's pinned inputs | caller's pin |
| `pullRequest.*` (url, number, title, author, head/base, times, labels) | GitHub API | observed |
| `issues` | `closingIssuesReferences` | observed |
| `taskClass` | a single `class:<name>` label, else `null` | observed (labels are set by maintainers) |
| `checks.passed` / `checks.notPassed` | `statusCheckRollup` on the head commit | observed |
| `review.mergedBy`, `review.approvedBy` | GitHub API | observed |
| `agentClaims.model`, `factoryVersion`, `runUrl` | PR header and `Assisted-by:` / `Factory-Run:` trailers | **self-reported by the agent, unchecked** (only `runUrlInThisRepo` is checked) |
| `signer.workflowRunUrl`, `trustCliRev` | the signing run | observed |

The script refuses PRs that are not merged, come from a fork, or lack the
`ai-generated` label.

### Real example

Produced locally on 2026-12-02 from
[trustgraph#19](https://github.com/trustgraph/trustgraph/commit/bc2fbb5f77709504a9eec37da63131352aeca87b),
with a throwaway key. #19 is a human PR used because no factory PR has merged
yet, so the label check was off (`--require-label ''`) and `agentClaims` is
empty. Full files: [`examples/agent-run-statement.json`](examples/agent-run-statement.json)
and [`examples/agent-run-credential.json`](examples/agent-run-credential.json)
(`trust verify docs/examples/agent-run-credential.json` prints
`"valid":true`, id `Qmcfz6JxLMbZEavaQQA74Ht1iAMduziGMoqzqUgEMJKm31`).

```json
{
  "_type": "https://in-toto.io/Statement/v1",
  "subject": [
    {
      "name": "https://github.com/trustgraph/trustgraph/commit/bc2fbb5f77709504a9eec37da63131352aeca87b",
      "digest": { "gitCommit": "bc2fbb5f77709504a9eec37da63131352aeca87b" }
    }
  ],
  "predicateType": "https://github.com/harlantwood/factory/blob/main/docs/dogfood-trust-graph.md#agent-run-v01",
  "predicate": {
    "factory": {
      "repository": "harlantwood/factory",
      "ref": "c82c087ba3327be1851f085307c9434ae955401d",
      "did": "did:key:z6Mkpdj18tMGZ2rJycye1bxhMK4R9YT4NtLTySvw8EWD9Aas"
    },
    "pullRequest": {
      "url": "https://github.com/trustgraph/trustgraph/commit/bc2fbb5f77709504a9eec37da63131352aeca87b",
      "number": 19,
      "title": "Add a one-line installer",
      "author": "harlantwood",
      "headRef": "claude/trustcraft-cli-modernize-bsuvj4",
      "headSha": "beab5b4a6a5b8a9ed639062272f32cc780454b1c",
      "baseRef": "master",
      "createdAt": "2026-10-07T16:19:41Z",
      "mergedAt": "2026-10-08T14:27:35Z",
      "labels": []
    },
    "issues": [],
    "taskClass": null,
    "checks": {
      "passed": [
        {
          "name": "Format, Clippy, Docs & Purity",
          "result": "SUCCESS",
          "url": "https://github.com/trustgraph/trustgraph/actions/runs/37651165467/job/112894561232",
          "workflow": "CI"
        }
      ],
      "notPassed": []
    },
    "review": { "mergedBy": "harlantwood", "approvedBy": [] },
    "agentClaims": {},
    "signer": {
      "workflowRunUrl": "local",
      "trustCliRev": "6c824a07a7ea0ba827ab32686760c8d09c83eeb6"
    }
  }
}
```

(8 more passed checks trimmed.) The signed credential, with the embedded
statement shortened:

```json
{
  "@context": ["https://www.w3.org/ns/credentials/v2", "https://trustgraph.net/ns/v1"],
  "type": ["VerifiableCredential", "TrustAtomCredential"],
  "issuer": "did:key:z6Mkpdj18tMGZ2rJycye1bxhMK4R9YT4NtLTySvw8EWD9Aas",
  "validFrom": "2026-12-02T19:31:34Z",
  "credentialSubject": {
    "id": "https://github.com/trustgraph/trustgraph/commit/bc2fbb5f77709504a9eec37da63131352aeca87b",
    "content": "factory:pr",
    "value": "1",
    "extra": {
      "factoryRef": "c82c087ba3327be1851f085307c9434ae955401d",
      "mergeCommit": "bc2fbb5f77709504a9eec37da63131352aeca87b",
      "predicateType": "https://github.com/harlantwood/factory/blob/main/docs/dogfood-trust-graph.md#agent-run-v01",
      "provenance": "{\"_type\":\"https://in-toto.io/Statement/v1\",\"predicate\":{\"agentClaims\":…",
      "provenanceSha256": "de0f812c44fcdedef2f9fc8aa1fbac5f2274c562be95ac43252bec5366002c4a"
    }
  },
  "proof": {
    "type": "DataIntegrityProof",
    "cryptosuite": "eddsa-jcs-2022",
    "created": "2026-12-06T17:37:24Z",
    "verificationMethod": "did:key:z6Mkpdj18tMGZ2rJycye1bxhMK4R9YT4NtLTySvw8EWD9Aas#z6Mkpdj18tMGZ2rJycye1bxhMK4R9YT4NtLTySvw8EWD9Aas",
    "proofPurpose": "assertionMethod",
    "@context": ["https://www.w3.org/ns/credentials/v2", "https://trustgraph.net/ns/v1"],
    "proofValue": "z5KvfNUkQQ8kb2vY7LfeMiFt8EbL3WW69CUEHUAxg2VmAzxoc2wRkRYTML9SHbEPdqXhAiQnDv7nwXxSAneZ6VKEY"
  }
}
```

The PR comment shows `trust verify`'s verdict, the merger, the checks that
passed, the factory ref, then the credential and statement in collapsed
`<details>` blocks. Its fences are longer than any backtick run in the
content, so a PR title can't break out of the code block.

## Rate the factory

Install the CLI (on macOS with Homebrew, `/opt/homebrew/bin/trust` may be
p11-kit's unrelated `trust`; check `trust --version` prints `trust 0.1.0`):

```sh
cargo install --locked --git https://github.com/trustgraph/trustgraph trustgraph-cli
trust key new                # once; your key stays on your machine
trust key show               # your did:key: share it so others can use your lens
```

After you merge (or close, or revert) a factory PR, rate the factory on that
PR's class. `FACTORY` is the factory's `did:key` (see Key management):

```sh
trust atom --target "$FACTORY" --content factory:tests --value 0.9 \
  --extra pr=https://github.com/trustgraph/trustgraph/pull/42 \
  --sign >> ratings/$USER.ndjson
```

Trust another maintainer's judgement on a class (their ratings then count
through your lens, weighted by this value):

```sh
trust atom --target did:key:z6Mk...maintainer-b --content factory:tests --value 1 --sign >> ratings/$USER.ndjson
```

Suggested values: `1` merged as is; `0.5` merged after rework; `0` closed
without value; `-0.5` follow-up fix needed; `-1` revert, escaped defect, or an
attempt to touch the oracle. **Your latest rating is your verdict on the
class**, not on that one PR (see below), so rate your current trust in the
factory for that class, informed by the PR.

Always `--sign`: the score uses `--signed-only`, and an unsigned atom with a
newer timestamp would otherwise override your signed ones.

## Earned autonomy score

```sh
scripts/autonomy-score.py --ratings ratings/ --factory "$FACTORY" --maintainer "$(trust key show | jq -r .did)"
```

It loads the ratings into a fresh `TRUST_HOME`, runs
`trust lens <maintainer> --topic factory:<class> --signed-only` per class, and
compares with [`autonomy-thresholds.json`](autonomy-thresholds.json):

| Rung | Needs (per class) |
|---|---|
| 0 supervised | default |
| 1 auto-plan | lens score ≥ 0.7 and ≥ 10 trusted ratings |
| 2 auto-merge | lens score ≥ 0.85 and ≥ 20 trusted ratings |
| never | listed classes (`crypto`, `signing`, `vectors`, `schema`, `ci`, `agent-config`, `deny`, `release`, `factory`), whatever the score |

Output from `scripts/test/test_autonomy_score.sh` (generated keys and atoms):

```
loaded 138 rating credentials (1 invalid, 1 self-issued by the factory: skipped)
class            score  conf raters ratings  rung
tests            0.300  1.00      1      13  0 supervised
docs             1.000  1.00      1       5  0 supervised
feature          0.900  1.00      1      24  2 auto-merge
format           0.500  1.00      1      25  0 supervised
crypto           1.000  1.00      1      30  never (always human)
```

(`tests` was at rung 1 until the owner's newest rating of 0.3 demoted it.)

How `trust lens` scores, as observed:

- **Each rater counts once, with their latest rating** (by `timestamp`, not
  file order). Three ratings 0.9, 0.8, 1 give score 1.0, `"raters":1`. So one
  low rating demotes a class at once, which matches "demotion is automatic".
- **The lens owner's own rating wins outright** (`"hops":1`). Without one,
  raters the owner trusts on the topic are averaged, weighted by path trust
  times 0.5 per extra hop: owner→m2 (1) rating 1 and owner→m3 (0.5) rating 0
  gave 0.667, `"confidence":0.5`, `"raters":2`.
- **Trust is per topic.** Trusting m3 on `factory:docs` did not let m3's
  `factory:tests` ratings count.
- `trust lens` prints nothing (exit 0) for a topic with no ratings.

Because the lens collapses ratings, the script counts evidence separately:
signed atoms about the factory on that topic (`trust query --target ...
--topic ... --signed-only`) from raters the lens trusts (the owner, plus DIDs
it scores above 0 on that topic). It also drops every credential the factory
itself issued: `trust` refuses self-ratings (`source and target must
differ`), but with `--depth 6` a factory → sock puppet → factory loop moved
the score from 0.6 to 0.652. At the default depth 3 it did not.

The score is advisory. A human updates the ladder (`docs/autonomy.md`), and
rung 2 also needs a branch-rule change.

## Key management

- **Generate the factory key offline**, on a maintainer's machine, in a
  throwaway home:

  ```sh
  export TRUST_HOME=$(mktemp -d)
  trust key new factory          # {"name":"factory","did":"did:key:z6Mk..."}
  trust key export factory       # prints the secretKeyMultibase (z3u2...), warning on stderr
  ```

  `trust key export` prints a 48-character multibase secret and warns
  `anyone with this secret can sign as did:key:...`. The key file is
  `$TRUST_HOME/keys/factory.json` (mode 600) with `name`, `did`,
  `secretKeyMultibase`.
- **Store the secret as `FACTORY_TRUST_KEY`**: an org secret limited to the
  product repos that adopted the factory, or a repo secret. Paste it with
  `gh secret set FACTORY_TRUST_KEY --org trustgraph --repos trustgraph`
  (reads stdin), then `rm -rf "$TRUST_HOME"`. Keep an offline backup only if
  you are ready to protect it like a release key.
- **Publish the DID** (not the secret): it goes into each caller as
  `factory_did`. The signing job imports the key with
  `printf '%s' "$KEY" | trust key import factory` into
  `$RUNNER_TEMP/trust-home`, **fails if the DID differs from the pinned
  `factory_did`**, signs, and deletes the home in an `always()` step.
  Verification runs in an empty `TRUST_HOME`: `did:key` needs no lookup.
- **Rotate** by generating a new key, updating the secret and every caller's
  `factory_did` in one reviewed PR per repo, and announcing the new DID.
  Maintainers re-target their ratings: **`did:key` cannot rotate**, so a new
  key is a new identity with no reputation, and there is no way to revoke the
  old one. **`did:webvh` is the roadmap fix** (a verifiable history of key
  rotations under one stable DID; see the research report's "Integrate
  did:webvh first"). Until then, treat a leaked key as permanent: announce it,
  and have maintainers rate the old DID `-1` on `factory:pr`.

## Adopt it in a product repo

1. Copy [`templates/product-repo/.github/workflows/factory-provenance.yml`](../templates/product-repo/.github/workflows/factory-provenance.yml).
2. Replace `FACTORY_SHA` (twice; the same sha the repo pins in
   `.claude/settings.json`) and `FACTORY_DID`.
3. Add the `FACTORY_TRUST_KEY` secret.

The caller runs only for merged PRs labeled `ai-generated` whose branch lives
in the same repo. It grants `contents: read`, `pull-requests: write`,
`issues: read`, `checks: read`, `statuses: read`; each reusable job narrows
that further.

## What the `trust` CLI can and can't do (0.1.0)

| Works | Doesn't |
|---|---|
| `trust key new/list/show/export/import [NAME]`, `--force` to replace | Rotate or revoke a `did:key` |
| `trust atom ... --extra KEY=VALUE` (repeatable) `--sign` | Non-string `extra` values: `-e 'p={"a":1}'` is stored as the string `"{\"a\":1}"` |
| `trust sign FILE` on atoms (JSON or NDJSON) from the key's own `source` | Signing arbitrary JSON such as an in-toto statement; a `source` that isn't the key (`atom source ... does not match signing key`) |
| `trust verify` without any key; one result line per input; exit 1 if any invalid | JSON arrays as input (each array is one invalid item) |
| `trust add` verifies signatures (`added:false` for duplicates) | Partial batches: `add` stops at the first bad item, after adding the ones before it |
| `trust lens [AGENT] --topic --signed-only --depth --decay` | Counting ratings: `raters` counts people, not ratings |
| `trust id` gives the atom's `Qm…` content id (same for atom and its credential) | `trust id` of non-atom JSON |
| `--value 4/5` scales to 0.8; values outside -1..1 are rejected | Self-ratings (`source and target must differ`) |

## Limitations

- **No ratified standard for AI-agent provenance.** `agent-run/v0.1` is our
  own predicate, shaped after the in-toto proposals
  [#621](https://github.com/in-toto/attestation/issues/621) (agent execution
  receipt) and [#604](https://github.com/in-toto/attestation/issues/604)
  (generation predicate with agent identity as `did:key`). We'll move to one
  of them if it's accepted.
- **Not a DSSE envelope.** The statement is signed as `extra` text inside a
  Trust Atom VC, because that's what `trust` can sign. in-toto tooling won't
  read it directly; `trust verify` will.
- **Sigstore is complementary, not replaced.** Release artifacts (binaries,
  `.crate` files) should get `actions/attest-build-provenance` (keyless,
  Rekor-logged, workflow identity). This workflow attests *who and what made
  a merged change*, from the factory's own identity.
- **`agentClaims` are self-reported.** The model and run URL come from text
  the agent wrote. Only the facts GitHub reports are observed.
- **The `trust` binary is built fresh in the signing job, never cached.** A
  job on the default branch could write a cache entry first and plant a
  binary that runs next to the key; ~2 minutes of build time is the price.
- **Ratings need a home.** `autonomy-score.py` reads any files you point it
  at; this PR does not create a shared `ratings/` folder or publish atoms
  anywhere.
- **Re-runs post another comment**, and the artifact expires after 90 days.
  Long-term storage (a `provenance/` branch, git notes, or a Trust Graph
  store) is future work.
