# Lifecycle, watching and the sweep

Contents: Watching · Lifecycle · Coordinator sweep. Core rules: `SKILL.md`.

## Watching

- One PR: `scripts/pr-thread-watch.sh --poll 60 <pr>`. The coordinator's queue: `scripts/pr-sweep.sh`.
- No event-stream monitor: run the thread watch in the background with `--until-change --state <file>`; it exits on
  its first new line. Restart it after each wake with the same state file.
- The sweep exits only on `WATCH-END|rearm` (`references/harness.md`, "Long watches"). Pair it with a background
  command that exits on the watch file's first new line.
- Under T3, a top-level thread may use `watch_pull_request` when `references/harness.md`, "Watching under T3", allows
  it.

## Lifecycle

```
coordinator: triage → branch + draft PR (body: Refs/Closes #N, intended
             files, scope) → assign implementer + review owner
implementer: verify premise → build → push → mark ready
review owner: read thread once → PRESCOPE in claim (docs-only → 1 round;
             code → N rounds, a fresh read if owner or subagent edited;
             complex code → a cold-read round last) → subagent per round
finding:     reviewer posts finding + BLOCKS verdict; implementer: hold →
             fix → ack by id → clear
signoff:     owner posts verdict + signoff (head=), releases. Label and CI
             only when `docs/agents/pr-merge.md` says so: the PR goes
             SILENT, queued for a batch
batchable:   signoff on current head, no open finding, no hold, no activity
             since signoff (release and a finding-ack at the signed head
             exempt, #45), suites not known-red
             ← aos-status READY
coordinator: orders batchable set by collision matrix → spawns merger
merger/PR:   as is (default): no conflict → merge the signoff head; no CI
             unless `docs/agents/pr-merge.md` says so;
             main gated after the wave (`docs/agents/pr-merge.md`, "Merge
             economy")
             --bring-forward (when: pr-coordinator, Stage 3, step 4):
             `gh pr update-branch` → merger checks the shape itself
             (aos-status refuses the merged head): signoff head = FIRST
             parent, second parent on `origin/<base>` → verify → add
             ci-signoff (the ONE CI run) → green → merge
conflict:    the sweep's CONFLICT on a signed-off PR → coordinator posts
             action=reopen. At landing: CONFLICTING or update-branch
             refuses → the script names the paths → action=reopen.
             Both → implementer merges `origin/<base>` onto
             the signoff head (one merge commit, conflicted paths only),
             posts hold-clear → RESOLUTION VERIFY, never a fresh round
resolution   `resolution-verify.sh <signoff head> <merged head> --base
verify:      origin/<base>` (exits 2 without `--base`). CLEAN: owner
             re-posts signoff at the merged head, no reader. READ: ONE
             reader over those hunks only (the last owner with its reviewer;
             a fresh owner only if gone); no prescope, no wider scope
CI red:      (--bring-forward only) a non-suite step failure is re-run once
             by the script. A suite red: label removed, action=reopen,
             batch stops; the sweep routes the fix and re-signoff
reopen:      anyone (removing ci-signoff where present); sweep shows
             REOPENED on a label drop, REVIEW once unsigned
split:       action=split-request → coordinator re-triages the issues
```

## Coordinator sweep

Each tick is all script; limits are coordinator config. One flag per PR. What each flag means: the
`scripts/pr-sweep.sh` header. What the coordinator does on each: pr-coordinator, Stage 2.
