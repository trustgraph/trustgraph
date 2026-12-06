# Installing the pr-* skills in another repo

Contents: Tools · Install the skills · Update the skills · Make local edits · Write .aos-pr-skills.env · Give the repo its own scripts ·
Set up CI and labels · Set up the project board (optional) · Set up T3 watching · Set up T3 worktrees (optional) ·
Set up the seat hook (optional) · Write the policy docs · Write the docs the skills cite · Point AGENTS.md at them.

Skills and scripts are the same in every repo. Repo facts go in `.aos-pr-skills.env` (scripts) and the dev docs (agents).

## Tools

`bash`, `git`, `gh` (logged in), `jq`, `uv`. Run Python scripts with `uv run --script`, never `python3`.

## Install the skills

The upstream repo is `airstack/pr-skills`. Each release is a `v*` tag, and tags never move.

1. From the target repo's root, run the update tool from a clone of the tag:
   ```sh
   git clone -q --depth 1 --branch <tag> https://github.com/airstack/pr-skills.git /tmp/pr-skills
   uv run --script /tmp/pr-skills/.agents/skills/pr-protocol/scripts/aos-skills-update.py --tag <tag>
   ```
   It copies every file under `.agents/skills/` at the tag and writes `.aos-pr-skills.lock`. Other repos'
   skills go in the same directory and stay untouched. A repo whose copy equals a tag byte for byte passes
   `--base <that tag>` once instead. Any other copy: delete `.agents/skills/pr-*` first and install with `--tag`.
   `--base` prints `WARN|base-mismatch|files=<n>` when the copy differs from the tag: each such file then reads as
   a local edit.
2. Harness skills dir: `mkdir -p .claude && ln -s ../.agents/skills .claude/skills` (remove a real one first).
3. Add `.agents/skills/pr-*/tests` to pytest, never also via the symlink. No pytest setup:
   `uv run --no-project --with pytest python -m pytest .agents/skills/pr-*/tests`. Tests marked `consumer` check
   the target's own docs; the rest use `tests/fixture.aos-pr-skills.env`.
4. Add `__pycache__/` and `.pytest_cache/` to `.gitignore`.
5. Commit `.aos-pr-skills.env` and `.aos-pr-skills.lock`. Ignoring them works on one machine only: scripts read the
   primary checkout's copy from a worktree, but CI and other clones have none.
6. Fleet hooks are optional and go in `.claude/settings.json`, never in skill frontmatter. The one hook: "Set up the
   seat hook (optional)".

## Update the skills

1. `.agents/skills/pr-protocol/scripts/aos-skills-update.py` updates to the newest tag; `--tag <tag>` picks one.
2. Read each line:
   - `UPDATED|`, `REMOVED|`: the file now matches the tag.
   - `LOCAL|`: a local edit stays. `state=merged` means it was merged with an upstream change.
   - `CONFLICT|`: resolve the markers by hand. `reason=upstream-deleted`: keep the file or delete it.
   - `PATCH|... state=expired`: the tool dropped that patch line. Check that the upstream fix landed.
3. Exit 1 means a conflict. Resolve each one, then run the tests.
4. Commit the files and the lock in one commit.

`--check` writes nothing. It prints `LOCAL|` per edited or deleted file, `PATCH|` per allowed edit, and `BEHIND|`
when a newer tag exists. Under `AOS_SKILLS_LOCAL_EDITS="no"` it exits 1 on a `LOCAL|` line: run it in CI.

## Make local edits

- **Default (`AOS_SKILLS_LOCAL_EDITS="yes"`):** edit any upstream file. The next update merges it three ways
  against the locked tag. A file you add under `.agents/skills/` is yours: the tool never reads or touches it.
- **Strict (`"no"`):** every change goes upstream first, and so does a new file inside an upstream skill's
  directory (`LOCAL|... state=added`). Your own skills go in their own directories. For an urgent fix, edit or add
  the file and add `patch <path> <upstream PR or issue url>` to the lock. `--check` allows it until the next update
  drops the line.
- To offer a change upstream, open an issue on the upstream repo.

## Write .aos-pr-skills.env

At the repo root, the one fixed path. Each value line is `KEY="value"` only. Scripts read, in order: the file
`AOS_PR_SKILLS_ENV` names, the checkout's own file, the primary checkout's file. List values split on spaces:
check and label names must have none.

| key | what the scripts do with it |
| :--- | :--- |
| `AOS_SKILLS_UPSTREAM` | optional: `aos-skills-update.py` source, `owner/repo` on GitHub or a git URL or path; default `airstack/pr-skills` |
| `AOS_SKILLS_LOCK` | optional: the lock file, relative to the repo root; default `.aos-pr-skills.lock` |
| `AOS_SKILLS_LOCAL_EDITS` | optional: `yes` (default) or `no`; `no` makes `aos-skills-update.py --check` exit 1 on an edit or an added file with no patch line, and refuses an ignored env file or lock |
| `AOS_DIR` | optional: the machine-local fleet dir (workspaces, board, seats, reports, upstream cache), relative to the primary checkout or absolute; default `.aos` |
| `AOS_CI_CHECKS_DEFAULT` | checks `ci-signoff` starts; `--bring-forward` waits on them; `aos-status.sh` reads red or running as not ready (absent passes). Never required in branch protection (a default landing runs no CI) |
| `AOS_VERIFY_CMD` | `--bring-forward` pre-merge verify, called with `<pr> <head>`; not on PATH = every landing refused |
| `AOS_GATE_RUNNER` | the pre-merge gate runner, relative to the repo root |
| `AOS_SUITE_STEP_PREFIX` | the CI step-name prefix that means a suite ran |
| `AOS_BASE_BRANCH` | the branch a new draft PR starts from |
| `AOS_GENERATED_PATHS`, `AOS_GENERATED_EXCEPT` | optional: generated-file globs (`*` matches `/`) and exceptions. `pr-merge-land.sh` stops a PR touching one when its signoff head lacks the base tip and the base changed a generated path or generator input since that head's merge base (#52). The repo's CI must check its generated files on each push to the base: the narrow rule relies on it. Empty: never stops |
| `AOS_GENERATED_INPUTS` | optional: generator-input globs (a generator's code, templates, config). A base change to one stops like a generated path. A PR that changes one keeps the strict rule: its signoff head must hold the base tip (#52). Limit (#54): the guard checks only a PR that changes a generated path. A PR that changes only a generator input is not checked. The repo's CI check on each push to the base finds a stale output that such a PR leaves |
| `AOS_GENERATED_MATCH` | optional: `any` (default) or `file`. `file` (#56): the guard stops only when the base changed a generated file that the PR also changes (or renamed away); a generator input still counts. Risk: a base change in one package can leave another package's output stale. Set it only when the repo's CI checks its generated files on each push to the base |
| `AOS_GENERATED_CI` | optional: `yes` or `no` (default). `yes` (#56): where the guard would stop, `pr-merge-land.sh` brings the PR forward instead, and the CI run on the merged head decides. No seat refresh and no re-signoff. The turn is held for that CI run. Set it only when the repo's CI fails on a stale generated file on every head it checks |
| `AOS_MERGE_ASIS_CI`, `AOS_MERGE_RISK_PATHS`, `AOS_MERGE_NOCI_PATHS` | optional: `yes` = `pr-merge-land.sh` merges as is only on a green CI run at the signoff head (the review owner adds `ci-signoff` at signoff), with no file the base gained since among the PR's files or the risk globs; else it brings the PR forward. A PR whose every file matches a no-CI glob (no `/` = root-level only) merges as is with no run and no label. Absent: neither check |
| `AOS_WORKTREE_ROOT` | where every worktree lives, relative to the primary checkout |
| `AOS_WORKTREE_HOOK` | optional: shell command preparing a new tree ("Set up T3 worktrees") |
| `AOS_PRIMARY_LINK_CHECK` | optional (#62): a command that finds the primary's `node_modules` links into a worktree. `primary-dirty.sh` runs it with `bash -c` in the primary, with `AOS_PRIMARY` set. Exit 0: none. Exit 1: found; stdout line 1 is the count, line 2 the fix. Then the sweep prints `PRIMARY\|NODE_MODULES\|<n> link(s) into a worktree\|fix=<text>`. Another exit: `PRIMARY\|ERROR`. Empty: no check |
| `AOS_PRIORITIES`, `AOS_KINDS` | the priority and kind labels, highest priority first |
| `AOS_PARKED` | labels never scheduled, where a missing priority is no news |
| `AOS_UNSCHEDULED` | labels not scheduled, where a missing priority is still news |
| `AOS_NOT_AREA` | provenance or process labels, never an area a lane could own |
| `AOS_SETTLE_GUARD` | optional: `t3-thread.py guard` when T3 settles threads on merge: `pin` (until `done`) or `none` (default: stop) |
| `AOS_DONE_SETTLE` | optional: `yes` makes `t3-thread.py done` settle the thread; `no` is the default |
| `AOS_DONE_PREFIX` | optional: title mark `done` adds and `start` removes; default `✅ ` |
| `AOS_DONE_PRUNE` | optional: a worktree prune command `done` runs; a failure prints one `WARN|` line; empty = none |
| `AOS_MERGE_REAP` | optional: a command `pr-merge-land.sh` runs with the PR number after it lands it (remove that PR's worktrees); a failure is one `WARN reap:` note; empty = none |
| `AOS_WORKTREES_WARN_DIR` | optional: the worktree root `worktree-size.sh` measures; default `~/.t3/worktrees` |
| `AOS_WORKTREES_WARN_GIB` | optional: its size limit in GiB; over it, one `WARN|worktrees|` line on stderr; `0` = off; default `50` |
| `AOS_THREAD_TITLES` | optional: `template` (default, from `board.py title`) or `generate` (T3 regenerates after the first answer) |
| `AOS_REPORTS_DIR` | optional: the report store of `aos-reports.py` and pr-report (its `pr-reports/` folder); default `$AOS_DIR/reports` (machine-local) |
| `AOS_PRUNE_DAYS` | optional: `aos-prune.py` deletes a closed PR's workspace and an issue brief this many days after their newest file; default 7 |
| `AOS_SESSION_REPORTS` | optional: roles owing a session report, e.g. `pr-director pr-coordinator`; `t3-thread.py done` refuses them until it exists |
| `AOS_HEAVY_RECIPES` | optional: whole-suite `just` recipes pr-session-analyze counts; default `test test-all` |
| `AOS_PROJECT` | optional: project board `<owner>/<number>`; `aos-project.py status` works without |
| `AOS_EXPECT_CACHE_TTL` | optional: expected cache TTL, e.g. `main=1h sub=5m`; pr-session-analyze flags others |
| `AOS_AUTO_COMPACT` | optional: `on` = seat hook queues `/compact` past `aos-compact-max`; default off |
| `AOS_SKILL_NAME_CHECK`, `AOS_SKILL_NAME_ALLOW` | optional, read by `tests/test_pr_protocol_core.py`: `off` stops its check that no file under `pr-*/` names the repo (default `on`). The allow list holds words that contain a common-word repo name and may stay, e.g. `docs/agents` for a repo named `docs` |

## Give the repo its own scripts

- **Verify** (`AOS_VERIFY_CMD`, required): takes `<pr> <head>`; exit 0 only if the head may land; last line
  `RESULT: OK` or `RESULT: FAILED`; prints `moved under head` when the base moved.
- **Gate runner** (`AOS_GATE_RUNNER`, required only if a signoff names gates): `<runner> <pr> <oid> <cmd>...`; runs
  each gate on the head in its own installed worktree; exit 0 green, 1 red, 2 nothing ran; last line `RESULT:`.
- **Optional:** `prune-worktrees` (calls `sweep-test-homes.sh` if present), `mutate.py`, the `AOS_WORKTREE_HOOK`
  script. Absent: write "None: skip this step." under the doc section that names it.

## Set up CI and labels

1. CI starts its checks on the `ci-signoff` label. Branch protection must not require them.
2. CI names each suite step with `AOS_SUITE_STEP_PREFIX`.
3. Create labels `ready`, `held`, `design-wanted`, `active-board`, `ci-signoff`, `lane:<x>` per lane, and those
   `.aos-pr-skills.env` names.

## Set up the project board (optional)

View only (forge → board).

1. Pick a project. The seats' `gh` needs Write on it and `gh auth refresh -s project`.
2. Set `AOS_PROJECT="<owner>/<number>"`.
3. Run `scripts/aos-project.py setup` (adds fields; never deletes; re-runnable).
4. Add the views and workflows its `VIEW` and `WORKFLOW` lines print.
5. Run `scripts/aos-project.py sync`; after that `board.py watch` runs it.

## Set up T3 watching

A T3 watch wakes only on comments from accounts other than T3's own forge account.

1. Make a second forge account that can read the repos; give T3 its token. Never log the seats' `gh` in with it.
2. Write both account names in the machine's local notes (`references/harness.md`, "Watching under T3").

## Set up T3 worktrees (optional)

`scripts/create-worktree.sh <name>` cuts a tree under `AOS_WORKTREE_ROOT` and runs `scripts/prepare-worktree.sh`,
which runs `AOS_WORKTREE_HOOK`. Hook contract:

- Runs via `bash -c` in the tree root, never in the primary; env `AOS_PRIMARY`, `AOS_WORKTREE`.
- Non-zero exit: not ready; both scripts exit 1 (`create-worktree.sh` keeps the tree).
- To link untracked files: `scripts/worktree-link.sh <pattern>…` (globs over the primary's top level; existing names
  skipped).

For T3-made trees: commit a `t3.json` action (`command` = the repo's recipe or
`.agents/skills/pr-protocol/scripts/prepare-worktree.sh`, `runOnWorktreeCreate: true`, `async: false`). On each
machine, pull, choose "Import from t3.json", and remove other run-on-create actions.

## Set up the seat hook (optional)

Per-role compaction for Claude Code under T3 (no-op without T3). Limits are role-skill frontmatter `metadata`:
`aos-compact-at` (notice at end of turn; repeats every 50k more) and `aos-compact-max` (default 1.5×; notice at every
stop). `AOS_AUTO_COMPACT="on"` queues `/compact aos-seat-hook: …` once per crossing of the max.

Add to `.claude/settings.json` `hooks`, each running
`"${CLAUDE_PROJECT_DIR:-.}/.agents/skills/pr-protocol/scripts/aos-seat-hook.py" <arg>`:

| event | matcher | arg | timeout |
| :--- | :--- | :--- | :--- |
| `PostToolUse` | `Skill` | `skill` | 5 |
| `UserPromptExpansion` | — | `expansion` | 5 |
| `Stop` | — | `stop` | 15 |
| `PreCompact` | — | `pre-compact` | 5 |
| `SessionStart` | `compact` | `session-compact` | 5 |

Records go under `.aos/fleet/seats/`. Remove older `prompt`, `record`, `subagent-stop` entries. Optional
backstop in `env`, above every `aos-compact-max`: `"CLAUDE_CODE_AUTO_COMPACT_WINDOW": "400000"`.

## Write the policy docs

Policy docs hold the repo's choices; a policy rule replaces the skill default; a script refusal still wins.

1. Copy `references/templates/*.md` (six files) to `docs/agents/`.
2. Keep every heading. Replace "None: skip this step." with numbered rules where the repo has some; cite, never copy.
3. Give `docs/agents/testing.md` a "Test economy" section. To make some PRs lighter, map each review class and
   priority to a test plan there, and to a row in `pr-review.md`, "Review depth" (SKILL.md, "The PR plan").
4. Point the issue doc at `pr-issues.md` and the testing doc at `pr-merge.md`, "Merge economy".

## Write the docs the skills cite

Give each file the headings below (`—` = whole file). With nothing to say, keep the heading and write "None: skip
this step." `test_pr_protocol_core.py` checks every cite has a row and every row's heading exists.

| file | section | what it holds |
| :--- | :--- | :--- |
| `AGENTS.md` | — | the rules every role needs; the council models for a name |
| `docs/DEVELOPMENT.md` | — | the repo's policies; the entry after AGENTS.md |
| `docs/DEVELOPMENT.md` | Worktrees | cutting a tree, a detached reviewer's tree, reaping |
| `docs/DEVELOPMENT.md` | Trees | the top-level trees a sweep covers |
| `docs/DEVELOPMENT.md` | Docs-only PRs | PRs that land with no suite, or sign off with no rounds |
| `docs/DEVELOPMENT.md` | Versions | how the merger reports and bumps versions, and any checks before the bump |
| `docs/DEVELOPMENT.md` | Review focus | what counts as a defect, and what is left to the operator |
| `docs/agents/testing.md` | — | every test command and rule |
| `docs/agents/testing.md` | Which command | which command runs which suite |
| `docs/agents/testing.md` | Running a suite | running a suite, worker count, watching a live run |
| `docs/agents/testing.md` | Checks before a push | a seat's checks before each push |
| `docs/agents/testing.md` | Full suite and merge gates | the full suite, and the gates a signoff may require |
| `docs/agents/testing.md` | Reporting a run | quoting a run; finding a red run's failing tests |
| `docs/agents/testing.md` | Test tiers | which tier a new test goes in |
| `docs/agents/testing.md` | Coverage | proving a test fails; the mutation tool |
| `docs/agents/testing.md` | Move and rename PRs | proving a test-moving PR conserves the collection |
| `docs/agents/testing.md` | Scratchpad | how seats name their scratch files |
| `docs/agents/testing.md` | Test economy | targeted checks per push; each PR's test plan by class and priority |
| `docs/agents/issue-tracker.md` | — | how to file and read issues |
| `docs/agents/issue-tracker.md` | Labels | what each `.aos-pr-skills.env` label set means |
| `docs/agents/issue-tracker.md` | The issue skills | the triage, design-sweep and spec skills |
| `docs/agents/issue-tracker.md` | Backlog files | files of deferred ideas, promoted to an issue when scheduled |
| `docs/agents/pr-issues.md` | — | the repo's issue policy: filing, superseding, PR cuts |
| `docs/agents/pr-issues.md` | Who files | who may file, and how a filer tells a live director |
| `docs/agents/pr-issues.md` | Parent issues | how a build issue names its design or umbrella parent, and who closes the parent |
| `docs/agents/pr-issues.md` | Superseding issues | a director replacing small issues with one batch issue |
| `docs/agents/pr-issues.md` | Batching and PR cuts | issues per PR, size target, large waves, cut order, when a ready PR lands |
| `docs/agents/pr-review.md` | — | how deep the repo reviews each PR |
| `docs/agents/pr-review.md` | Review classes | which changed files make a PR security, performance, standard or docs |
| `docs/agents/pr-review.md` | Review depth | rounds, reads and cold read per review class (and priority) |
| `docs/agents/pr-review.md` | Review speed | when a round gets one reader per area |
| `docs/agents/pr-review.md` | Arc security round | the security round over all an arc landed, run by the coordinator |
| `docs/agents/pr-merge.md` | — | the repo's merge policy |
| `docs/agents/pr-merge.md` | Merge economy | when a signed-off PR merges as is; wave size; gating main; a red gate |
| `docs/agents/pr-merge.md` | Merge turn | the merge turn: who takes it, who orders, when it frees |
| `docs/agents/pr-seats.md` | — | the repo's rules for the long-running seats |
| `docs/agents/pr-improve.md` | — | what pr-skills-improve reads and may change |
| `docs/agents/pr-improve.md` | Reports to read | reports read beyond the session and analyze reports |
| `docs/agents/pr-improve.md` | Scope | files the improver may change; the rest becomes an issue |
| `docs/agents/pr-improve.md` | Sync | where a pr-\* skill change is synced (another repo's issue), or none |
| `docs/agents/pr-improve.md` | Hot fixes | broken steps the improver fixes and merges, not drafts |
| `docs/agents/pr-seats.md` | Compaction | when a seat resets context; when a coordinator starts a fresh implementer |
| `docs/agents/pr-seats.md` | Models and effort | the model and effort the coordinator names for each seat it starts |
| `docs/agents/pr-seats.md` | Seats at once | how many implementers may build while suites run on this machine |
| `docs/agents/pr-security.md` | — | the repo's facts for a security review (pr-security-review) |
| `docs/agents/pr-security.md` | The system | the line every slice brief uses to name the system |
| `docs/agents/pr-security.md` | Reviewers | the two models, their finding-id letters, measured cost |
| `docs/agents/pr-security.md` | Contract docs | docs whose promises the code must keep, and sections to read |
| `docs/agents/pr-security.md` | Reports | report location, naming, index, baseline |
| `docs/agents/pr-security.md` | Code search | the code-search command reviewers and slice briefs name |
| `docs/agents/pr-security.md` | Slices | slices, the lead's own reads, the apps variant |
| `docs/agents/pr-security.md` | Checklist | each slice's questions, by numbered section |
| `docs/agents/pr-security.md` | Where this repo breaks | the defect shapes earlier reviews found |
| `docs/agents/domain.md` | The design record | where specs, contracts, gates and rejected alternatives live |

## Point AGENTS.md at them

1. Read order: AGENTS.md, the machine's local notes, `docs/DEVELOPMENT.md`, the skill.
2. Under T3: `references/harness.md` for every session that opens or merges a PR.
