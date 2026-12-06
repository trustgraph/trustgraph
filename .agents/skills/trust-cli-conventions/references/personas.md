# Persona scenarios for the `trust` CLI

Each persona has a **goal** (what the user wants, in their words), a
**start** state, **probes** (things the session must try, at least once each),
and the **promises** it checks (from the README or `--help`). Discover the
commands through `--help` the way the persona would; the hints are for when
you're stuck.

Simulate other people with separate homes in the same session:
`TRUST_HOME="$REC_ROOT/bob" rec trust key new`. Multiple keys in one home
work too: `trust key new bob`, then `--key bob`.

---

## 1. New user, first ten minutes

- **Goal:** "I heard about Trust Graph. I want to rate my favorite sushi place
  and see what it looks like."
- **Start:** empty home, nothing but `trust` on PATH.
- **Probes:**
  - `trust` with no args, then `trust --help`. Do the examples make sense
    without reading the README? Is there a next step?
  - `trust info` before any key exists: does it say where things will go?
  - `trust atom -t https://sushi.example -v 0.9` **before** `trust key new`. Is
    the error actionable (U9)?
  - `trust key new`, then rate with `--value 4/5`, `--value 0.9` and `--value 1.5`.
    Is the scale explained?
  - Forget `--sign`, add the atom, then `trust query --signed-only`. Is it clear
    why it's missing?
  - `trust lens --topic sushi`, then a topic with no data. Empty output with
    exit 0 is a U20 judgment call; note how it felt.
- **Promises:** README Quick start, line by line. Values are `-1..=1` or
  `RATING/BEST`. "Only `source` and `target` are required."

## 2. Vouching between friends

- **Goal:** "Alice trusts Bob's taste in sushi. She wants to see the places Bob
  likes, weighted by how much she trusts him."
- **Start:** one home with two keys (`default` = Alice, `bob`), or two homes
  with exported atoms.
- **Probes:**
  - Alice vouches: `trust atom -t <bob-did> -c sushi -v 4/5 --sign | trust add`.
    How does she get Bob's DID? (`trust key show bob`, `trust key list`.)
  - Bob rates two places, one at `-1`. `trust atom --key bob …` and
    `TRUST_KEY=bob trust atom …`: which wins (U16)?
  - `trust lens --topic sushi`: is Bob's `-1` shown but not passed along? Do
    `hops`, `confidence` and `raters` match the README's explanation?
  - `--depth 1` hides Bob's picks; `--decay 0` and `--decay 1` change the scores.
  - `trust lens <bob-did> --topic sushi` (Bob's view from Alice's machine).
  - Alice rates Bob about `ramen`, not `sushi`. Does the sushi lens ignore it?
- **Promises:** "How the lens works" in the README: positive trust flows,
  decay after the first hop, distrust is shown but never passed along, and
  `--topic` filters the whole cascade.

## 3. Importing friends' atoms (and forgeries)

- **Goal:** "My friend sent me `friends-atoms.ndjson`. I want her ratings in my
  lens, and I don't want to be fooled by a tampered file."
- **Start:** a friend's home with signed atoms. How does the friend export
  them? There's no export command yet (roadmap phase 3: `trust publish`).
- **Probes:**
  - The friend tries `trust query --signed-only --full > friends-atoms.ndjson`.
    Today `trust add` rejects those records (`unknown field id`), and
    `| jq -c .credential` is needed in between (U19). Is that discoverable?
  - `trust add friends-atoms.ndjson`, then the same again (`"added":false`).
  - The same file as pretty-printed JSON, as concatenated JSON on one line,
    with blank lines, and empty. Are all accepted forms accepted, and are the
    errors clear?
  - **A forged item in the middle** (edit one `value`). What is stored, what
    is printed, and what is the exit code? Today `trust add` stores the items
    before the forgery, prints their results, then exits 1 (U4/U22).
  - `trust verify friends-atoms.ndjson` with one bad line: per-line results on
    stdout, exit 1.
  - Unsigned atoms from a friend: accepted? Visible with `--signed-only`?
  - `trust lens --topic sushi --signed-only` vs. without.
- **Promises:** "Bring in signed atoms from others (they are verified on the
  way in)." "Forged credentials never reach the store." `verify` "exits 1 if
  any are invalid."

## 4. Scripting and pipes power user

- **Goal:** "I want to script trust into a cron job and a `jq` pipeline,
  so I need clean streams and exit codes."
- **Start:** a home with a few dozen atoms (generate them in a loop with `rec_sh`).
- **Probes:**
  - `trust query | jq -c 'select(.value != null)'` and `trust query --full | jq .id`.
  - `trust query | head -1`: exit 0 and nothing on stderr (broken pipe, U3).
  - `trust lens --topic sushi --rollup | trust sign | trust add`: the README's pipeline.
  - `trust atom … | trust sign -` vs. `trust sign` with no args (stdin) vs.
    `trust sign file.json`.
  - `trust verify` with nothing piped: errors instead of hanging (U15). Under
    `rec`, stdin is `/dev/null`, so this shows the empty-input path.
  - `2>/dev/null` on a failing command: stdout is empty or clean NDJSON (U1, U4).
  - `--pretty` on every command that outputs JSON, including `id`, which prints
    bare IDs.
  - Exit codes: usage error (2), runtime error (1), invalid credential (1), success (0).
- **Promises:** "JSON in, JSON out, one item per line. Commands pipe into each
  other and into `jq`." "Add `--pretty` to any command for readable output."

## 5. Key custodian moving machines

- **Goal:** "I'm getting a new laptop. I need to move my identity safely and not
  leak my secret key."
- **Start:** a home with a `default` key and some signed atoms; a second empty
  home stands in for the new laptop.
- **Probes:**
  - `trust key export`: the secret goes to stdout only, with nothing echoed
    on stderr. Does help warn you to keep it safe?
  - `trust key export | TRUST_HOME=$REC_ROOT/new trust key import`: same DID
    on the new machine? Can it sign atoms that verify on the old one?
  - Import again without and with `--force`. Is the message clear (U21)?
  - Key file permissions in the new home: `stat -c %a` (Linux) or
    `stat -f %Lp` (macOS) on `keys/default.json` must give `600`.
  - Bad names: `trust key new "my key"`, `trust key new ../evil`,
    `trust key show missing`. Each should exit non-zero with an actionable
    message (exit 2 for invalid names).
  - Look for any path that takes the secret as a **flag** or prints it to
    stderr or logs (U13).
  - `trust key show`, `trust key list`, and `trust info`: none of them may
    print secret material.
- **Promises:** `key export` "Print a key's secret (secretKeyMultibase). Keep it
  safe!", `key import` "Import a secret key … from stdin", and the keystore is
  `0600` (roadmap).

---

## After each persona

- Count: commands run, notes, and how many notes are bugs vs. friction.
- Every probe above has at least one `rec` line. If you skipped one, note why.
- If a probe found nothing, still promote its clean blocks: they're cheap
  regression tests.
