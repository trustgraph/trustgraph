# AI Software Factories: State of the Art (as of Dec 2026)

Research date: 2026-12-02. Scope: what "software factory" / "dark factory" means, named approaches, recurring architectures, failure modes, how much humans stay involved, and metrics. Context: a factory built from Claude Code skills, subagents, hooks and GitHub Actions for a Rust CLI monorepo (trustgraph-rust-cli), with a human approving merges.

Source-quality note: some facts below came from WebSearch result summaries, not from fetching the page myself. These are marked **[search-summary]** and should be checked before anyone quotes them. Everything else comes from a primary page I fetched.

---

## 1. What "software factory" / "dark factory" / "lights-out" mean, and the leading named approaches

### Takeaway
A "software factory" is a system of harnessed agent loops that turns specs or issues into merged software, with humans owning the system rather than writing the code. A "dark" (lights-out) factory goes further and removes human code review, leaning entirely on automated verification (StrongDM is the canonical example, Feb 2026). By late 2026 practitioners have mostly settled on "light" factories: same pipeline, but a human reads and approves changes. They treat "dark" as something an individual loop earns, not the end state for the whole pipeline.

### Cited Findings

**Terminology and levels**
- Dan Shapiro, "The Five Levels: from Spicy Autocomplete to the Software Factory" (Jan 23, 2026), uses an SAE-style scale. Level 0 is manual. Level 1 hands discrete tasks like tests and docstrings to AI. Level 2 is pairing with AI, "you are not done". Level 3 has AI do senior-level coding while the human becomes "the human in the loop," spending the day reviewing code. Level 4 has the human write specs, craft skills, review plans and leave the AI running for long stretches: "You're not a developer," you're a PM. Level 5, the "Dark Factory," is a black box that turns specs into software. The name comes from Fanuc's robot factory where humans are "neither needed nor welcome." Shapiro says small teams of fewer than 5 people already work this way — [Dan Shapiro](https://www.danshapiro.com/blog/2026/01/the-five-levels-from-spicy-autocomplete-to-the-software-factory/)
- Addy Osmani, "Software Factories, Light and Dark" (Jul 20, 2026): "A software factory is harnessing loops at scale - the system that builds your software instead of you." He describes many harnessed loops fed by a work queue, drained through a review gate into production, with humans owning the whole thing from above. In a dark factory no human ever reads the code and only automated checks verify it. A lit factory runs the same pipeline with a human approving changes. **[search-summary]** — [addyosmani.com/blog](https://addyosmani.com/blog/); [Roger Wong summary](https://rogerwong.me/2026/08/software-factories-light-and-dark)
- Osmani's core thesis is that the bottleneck is verification, not generation. Dark factories pile up "comprehension debt" while tests stay green. He argues for "one light switch per loop": a loop earns lights-out operation only when its checks are "cheap, frequent, and hard to game." Humans own the "outer loop" (architecture, design decisions, review gates). **[search-summary]** — [addyosmani.com/blog](https://addyosmani.com/blog/)

**StrongDM Software Factory (the canonical dark factory)**
- Team of three (Justin McCarthy, Jay Taylor, Navan Chauhan), formed July 2025. Public write-up "Software Factories and the Agentic Moment" at factory.strongdm.ai, Feb 2026 — [Simon Willison, Feb 7 2026](https://simonwillison.net/2026/Feb/7/software-factory/)
- Rules: "Code **must not be** written by humans" and "Code **must not be** reviewed by humans." Benchmark: "If you haven't spent at least $1,000 on tokens today per human engineer, your software factory has room for improvement." Willison works that out to about $20k/month per engineer — [Simon Willison](https://simonwillison.net/2026/Feb/7/software-factory/)
- **Scenarios as holdout sets.** End-to-end "user stories" are stored *outside the codebase*, like a holdout set in ML training, and an LLM validates them. The idea is adapted from Cem Kaner's scenario testing (2003) — [Simon Willison](https://simonwillison.net/2026/Feb/7/software-factory/)
- **Satisfaction metric.** Instead of a boolean "test suite is green," they use a probabilistic measure: the fraction of observed trajectories through all scenarios that likely satisfy the user — [Simon Willison](https://simonwillison.net/2026/Feb/7/software-factory/)
- **Digital Twin Universe (DTU).** Behavioral clones of Okta, Jira, Slack, Google Docs/Drive/Sheets that replicate APIs, edge cases and observable behavior. Agents built them from public API docs as self-contained Go binaries. Tip from Jay Taylor: "Use the top popular publicly available reference SDK client libraries as compatibility targets," aiming for 100% compatibility. The DTU lets them run thousands of scenarios per hour with no rate limits or API costs, and test dangerous failure modes safely — [Simon Willison](https://simonwillison.net/2026/Feb/7/software-factory/); [HN comment](https://news.ycombinator.com/item?id=46924426#46931812)
- Named techniques: "Gene Transfusion" (agents pull patterns out of existing systems and reuse them), "Semports" (porting code between languages), and "Pyramid Summaries" (several summary levels so agents can skim, then zoom in) — [Simon Willison](https://simonwillison.net/2026/Feb/7/software-factory/) (originally factory.strongdm.ai/techniques)
- Released artifacts: **Attractor** (github.com/strongdm/attractor), their non-interactive coding agent, published as *three markdown spec files and no code*, meant to be fed to your own coding agent. **cxdb**, an "AI Context Store" holding conversation histories and tool outputs in an immutable DAG (about 16k lines of Rust, 9.5k Go, 6.7k TS) — [Simon Willison](https://simonwillison.net/2026/Feb/7/software-factory/)
- Willison's critique: he doubts "must not be reviewed by humans" is sensible given LLMs' "inhuman mistakes." He finds the patterns "far less interesting" at $1k/day/engineer and hopes they work on a $200/month plan. He is most interested in "how to get agents to prove their code works without reviewing every line" — [Simon Willison](https://simonwillison.net/2026/Feb/7/software-factory/)

**Geoffrey Huntley, "Ralph Wiggum" loop (Jul 14, 2025)**
- In its purest form: `while :; do cat PROMPT.md | claude-code ; done`. Huntley calls it "deterministically bad in an undeterministic world" — [ghuntley.com/ralph](https://ghuntley.com/ralph/)
- Principles:
  - One item per loop.
  - One spec file per topic.
  - `fix_plan.md` holds the prioritized TODO list and `AGENT.md` explains how to build and run.
  - The same plan and specs load every loop ("deterministic context allocation"; about 170k usable tokens cited).
  - The main context acts as a scheduler and subagents do expensive search and summarization. Only one subagent runs build/test.
  - "Back pressure" from tests, type checkers and static analyzers rejects bad output.
  - "Search before assuming not implemented."
  - Tune with "signs": "Each time Ralph does something bad, Ralph gets tuned - like a guitar."

  Source: [ghuntley.com/ralph](https://ghuntley.com/ralph/)
- Claims: a $50k contract delivered as an MVP for $297 using Amp (from a private message), and the CURSED language (LLVM-compiled) built by Ralph. Huntley says Ralph works poorly on *existing* codebases and is best for greenfield — [ghuntley.com/ralph](https://ghuntley.com/ralph/)

**Steve Yegge, Gas Town / Beads**
- Gas Town coordinates about 20–30 parallel Claude Code instances on one codebase. It has been described as "Kubernetes for AI coding agents." The roles, named after Mad Max:
  - **Mayor**: a persistent coordinator and chief of staff that the human messages.
  - **Polecats**: ephemeral workers, each in its own git worktree, that take one bead, submit a merge request and stop. Best for well-specified work.
  - **Refinery**: a merge-queue agent that serializes merges and resolves conflicts.
  - **Witness**: watches the workers and unsticks stuck ones.
  - **Deacon** and **Dogs**: town-level roles.
  - **Crew**: persistent workers you talk to directly.

  Workflow: "Cook a formula, sling it to a polecat, the witness watches, refinery merges." **[search-summary]** — [cloudnativenow.com](https://cloudnativenow.com/features/gas-town-what-kubernetes-for-ai-coding-agents-actually-looks-like/); [Andrew Lilley Brinker, Gas Town Decoded](https://www.alilleybrinker.com/blog/gas-town-decoded/); [Yegge, Welcome to Gas Town](https://steve-yegge.medium.com/welcome-to-gas-town-4f25ee16dd04)
- **Beads**: a git-backed issue tracker and "data plane (and control plane)." A bead can be a task, fix, MR or agent note. When a session crashes, the next one reads the beads and resumes. Beads was released in October 2025, before Gas Town. Gas Town 1.0.0 shipped April 3, 2026. Its successors are "Gas City" (orchestration toolkit) and "Wasteland" (links several towns) **[search-summary]** — [yegge.ai/gastown](https://yegge.ai/gastown); [leosimons.com](https://leosimons.com/2026/01/02/understanding-yegges-gas-town/)

**Anthropic guidance**
- "Effective harnesses for long-running agents" (Justin Young, Nov 26, 2025) lays out a two-part harness:
  - An **initializer agent** runs in session 1. It writes `init.sh`, `claude-progress.txt`, an initial git commit, and a **feature-list JSON** (200+ features for a claude.ai clone, all initially failing).
  - A **coding agent** runs every later session. It does one feature at a time, commits with descriptive messages, updates the progress file, and leaves the code "clean, mergeable."
  - Agents may only flip the `passes` field. "Removing or editing tests is unacceptable." JSON was chosen over Markdown because the model is "less likely to overwrite JSON inappropriately."
  - Session startup: `pwd`, read the git log and progress file, read the feature list, pick the highest-priority failing feature, run `init.sh`, then run a basic end-to-end test to catch breakage left by the previous session.

  Source: [Anthropic Engineering](https://www.anthropic.com/engineering/effective-harnesses-for-long-running-agents)
- Same post: the Puppeteer MCP server for end-to-end browser testing "dramatically improved performance." One open question is whether a single general agent or specialized agents (testing, QA, cleanup) does better — [Anthropic Engineering](https://www.anthropic.com/engineering/effective-harnesses-for-long-running-agents)
- Claude Code best practices (current docs) split instructions into two kinds:
  - **Non-deterministic**: the prompt, `CLAUDE.md`, skills.
  - **Deterministic**: hooks, deny rules, managed settings.

  "If something has to happen every time, make it a hook, a deny rule, or a managed setting. `CLAUDE.md` is for guidelines." "If you keep adding emphasis to a CLAUDE.md line and Claude still misses it, that's a sign the line belongs in a hook." — [Claude Code best practices](https://code.claude.com/docs/en/best-practices)
- The docs' checklist for unattended runs:
  1. Does it know what done looks like? (goal condition, spec file, or failing test)
  2. Can it check its own work? (test suite, Stop hook, review step)
  3. What's it allowed to touch? (permission rules, `dontAsk`, sandbox, worktree, the one branch it may push to)
  4. What stops it? (`--max-turns`, `--max-budget-usd`, spend limit)

  Source: [Claude Code best practices](https://code.claude.com/docs/en/best-practices)
- Claude Code GitHub Actions (`anthropics/claude-code-action@v1`) has two modes. **Interactive mode** responds to `@claude` in issues and PRs, including in a newly opened issue's title or body. **Automation mode** runs whenever a `prompt` input is set, on any event including cron. `prompt` can be a skill invocation (`/skill-name`, which needs `actions/checkout` first). CLI flags go through `claude_args` (`--max-turns`, `--model`, `--allowedTools`, `--mcp-config`). Built-in safety checks: the triggering user must have write access, and bot actors are rejected unless listed in `allowed_bots`, "which keeps bots from triggering Claude in a loop" — [Claude Code GitHub Actions docs](https://code.claude.com/docs/en/github-actions)
- GitHub Actions gotcha from the same docs: "GitHub doesn't trigger workflows on commits made with the default `GITHUB_TOKEN`." To get CI on Claude's commits, authenticate as the Claude GitHub App or a custom app token. On public repos, secrets are withheld from fork-PR runs. Scheduled workflows run only from the default branch and are disabled after 60 days of repo inactivity in public repos — [Claude Code GitHub Actions docs](https://code.claude.com/docs/en/github-actions)

**Vendor agents**
- GitHub Copilot coding agent has been renamed "Copilot cloud agent" (as of Apr 1, 2026). You assign an issue to Copilot, it immediately opens a **draft PR**, works on its own branch (typically `copilot/` prefix), and requests review. It cannot approve or merge its own PR. Rulesets and branch protection can block it unless admins configure a bypass. Actions workflows do *not* run automatically on its pushes and need "Approve and run workflows." A firewall restricts its network access. **[search-summary]** — [GitHub Docs: about coding agent](https://docs.github.com/copilot/concepts/agents/coding-agent/about-coding-agent); [GitHub Docs: use cloud agent](https://docs.github.com/en/copilot/how-tos/use-copilot-agents/cloud-agent/use-cloud-agent-on-github)
- Cursor: "35% of PRs merged internally at Cursor are now created by agents operating autonomously in cloud VMs." Cursor also reports a coordination lesson: agents without a hierarchy "held locks too long, became risk-averse, made small safe changes, and nobody took responsibility for hard problems." **[search-summary, original Cursor post not fetched]** — [via awesome-software-factories / search](https://github.com/varun1505/awesome-software-factories)

**Spec-driven development (SDD)**
- Birgitta Böckeler (Thoughtworks, on martinfowler.com, Oct 15, 2025) defines three levels. **Spec-first**: write the spec before the coding task. **Spec-anchored**: keep the spec and evolve the feature with it. **Spec-as-source**: humans edit only the spec. **Kiro** runs Requirements → Design → Tasks with "steering" files as memory and is mostly spec-first. **GitHub Spec Kit** runs Constitution → Specify → Plan → Tasks with branch-per-spec and is spec-first. **Tessl** aims at spec-anchored/spec-as-source, marks code "GENERATED FROM SPEC - DO NOT EDIT," and maps 1 spec to 1 file — [martinfowler.com](https://martinfowler.com/articles/exploring-gen-ai/sdd-3-tools.html)
- HumanLayer (Dex Horthy) "Research → Plan → Implement" (RPI). Phases run as subagents to isolate context. About 10,000 people downloaded the prompts. In 2026 it grew into a 7-stage "CRISPY/QRSPI" flow: Questions, Research, Design, Structure/Outline, Plan, Work, PR. Research questions are generated *without* the ticket's implementation goals, to avoid biasing the research. Horthy: "Do not outsource the thinking." **[search-summary]** — [ZenML LLMOps DB](https://www.zenml.io/llmops-database/evolution-from-rpi-to-crispy-multi-stage-workflow-for-production-coding-agents); [LinearB podcast](https://linearb.io/dev-interrupted/podcast/dex-horthy-humanlayer-rpi-methodology-ralph-loop)

### Inferences
- The field has two poles. StrongDM's dark factory relies on heavy spend plus external holdout scenarios and digital twins. The light factory (Osmani, LaunchDarkly, OpenHands, Anthropic docs) keeps a human at the merge gate. Our plan (human approves merges) matches the late-2026 consensus "light factory," roughly Shapiro Level 3 moving toward 4.
- For a Rust CLI, StrongDM's DTU idea maps to hermetic fakes of whatever the `trust` CLI talks to (DID resolvers, VC registries, network peers). Their "scenarios outside the codebase" idea maps to a held-out acceptance suite of CLI transcripts that the implementer agent cannot see or edit.
- Attractor shows a new artifact type: shipping specs-as-code for agents. The factory's own skills and subagent definitions can be treated the same way.

### Gaps
- I could not fetch Yegge's primary Gas Town post (HTTP 403). Role details come from secondary explainers.
- I did not research Factory.ai Droids, Cognition Devin, OpenAI Codex (cloud), AWS Kiro (beyond Böckeler) or Anthropic's Agent Skills announcement at the primary-source level, because of the tool-call budget. Their architectures and numbers are not covered here except where they appear in the merge-rate studies (section 5).
- I did not fetch Osmani's essay itself. The details are from search summaries.

---

## 2. Recurring architecture patterns

### Takeaway
The patterns that keep showing up:
- A queue of small, well-specified work items (feature-list JSON, `fix_plan.md`, Beads, GitHub issues).
- One item per fresh-context session.
- Durable state outside the context window (git commits plus progress files).
- Planner, implementer and reviewer roles kept separate, with the reviewer in a fresh context and often read-only.
- Git worktrees or cloud sandboxes for parallel work, with merges serialized through a queue.
- Deterministic gates (tests, type checks, Stop hooks, CI) that the agent cannot bypass.

### Cited Findings
- **State outside the context window**: `claude-progress.txt` plus git log plus a feature-list JSON, read at the start of every session — [Anthropic](https://www.anthropic.com/engineering/effective-harnesses-for-long-running-agents). The same idea appears as `fix_plan.md` + `AGENT.md` + specs reloaded every loop — [ghuntley](https://ghuntley.com/ralph/). Beads: "When a session crashes or hands off mid-task, the next session reads the beads and continues" **[search-summary]** — [cloudnativenow](https://cloudnativenow.com/features/gas-town-what-kubernetes-for-ai-coding-agents-actually-looks-like/)
- **One unit of work per session**: "Work on one feature at a time" — [Anthropic](https://www.anthropic.com/engineering/effective-harnesses-for-long-running-agents). "One item per loop" — [ghuntley](https://ghuntley.com/ralph/). Polecats take one bead and then stop **[search-summary]**.
- **Spec in a separate session from the build**: "Once SPEC.md exists, start a fresh session to build from it, so the build begins with a clean context and a written definition of done." — [Claude Code best practices](https://code.claude.com/docs/en/best-practices)
- **Fresh-context reviewer**: `/code-review` "reviews the diff in a fresh subagent that never saw your conversation. It isn't swayed by the reasoning that produced the code." A reviewer subagent with only `tools: Read, Grep, Glob` "can't edit anything, and that limit is enforced by Claude Code rather than requested in a prompt." Prompt it to "report gaps that affect correctness and skip style," because "A reviewer that's asked to find problems will always find *something*. If you fix every finding, you end up with extra abstraction layers and tests for cases that can't happen." — [Claude Code best practices](https://code.claude.com/docs/en/best-practices)
- **Subagents are for parallelism and a fresh pair of eyes, not for smarter answers**: "Handing the same task to a subagent doesn't make the answer any better. A fresh reviewer does help." Subagents cost tokens and can be slower because they have to re-gather context — [Claude Code best practices](https://code.claude.com/docs/en/best-practices)
- **Worktrees for parallelism**: `claude -w <name>` creates a worktree. `.worktreeinclude` copies needed gitignored files. `claude -p --worktree` runs must be cleaned up manually. `/batch` splits a mechanical change into 5–30 units, each in its own worktree opening its own PR — [Claude Code best practices](https://code.claude.com/docs/en/best-practices). Gas Town polecats each get their own worktree, and a Refinery agent serializes merges **[search-summary]**.
- **Headless loops**: `claude -p` for CI, git hooks and shell loops. `--bare` skips repo hooks, skills, `CLAUDE.md` and MCP for reproducible runs, but hooks passed with `--settings` don't run under `--bare`. `--permission-mode auto` works with `-p`. Use `/schedule` cloud tasks for work that runs while the laptop is closed. "Before you leave a cloud scheduled task running, protect `main` with a GitHub branch rule the task can't bypass. And watch the first few runs of anything new before trusting it unattended." — [Claude Code best practices](https://code.claude.com/docs/en/best-practices)
- **Deterministic done-gates**: a Stop hook that exits 2 sends Claude back to work, with stderr fed back as the reason. It caps out after 8 consecutive blocks (`CLAUDE_CODE_STOP_HOOK_BLOCK_CAP`). `/goal <condition>` has a separate model check the condition every turn. Use PreToolUse hooks to block edits to protected paths, and `onFailure: "block"` so a crashing hook fails closed. "Keep the enforced set small… If you ever find yourself at forty of them, most are probably preferences." — [Claude Code best practices](https://code.claude.com/docs/en/best-practices)
- **Back pressure**: tests, type checkers and static analyzers make the loop converge. Only one subagent runs build/test — [ghuntley](https://ghuntley.com/ralph/)
- **Keep CLAUDE.md short**: it should hold only what can't be inferred from the code, such as exact test, typecheck and lint commands, how to run a single test, and env vars. Team procedures go in skills, which load only on demand. Side-effecting skills get `disable-model-invocation: true` — [Claude Code best practices](https://code.claude.com/docs/en/best-practices)
- **Context-budget management**: Horthy's "dumb zone" says quality degrades past about 40% context utilization, and HumanLayer recommends staying in the 40–60% range with intentional compaction and phase subagents **[search-summary]** — [LinearB](https://linearb.io/blog/dex-horthy-humanlayer-rpi-methodology-ralph-loop). Note the 2026 Claude Code docs disagree in part: "Running out of context is rarely the problem anymore" — [Claude Code best practices](https://code.claude.com/docs/en/best-practices)
- **Hierarchy beats peer coordination**: Cursor saw flat peer agents become risk-averse and leave hard problems alone **[search-summary]**. Gas Town uses an explicit Mayor/Witness/Refinery hierarchy.
- **Release safety net**: LaunchDarkly put all generated code behind feature flags, with agentic review per flag, visual regression (Meticulous) and internal dogfooding. The work was delivered in 22 phases, later 34, one at a time — [LaunchDarkly, Aug 3 2026](https://launchdarkly.com/blog/building-a-software-factory-on-our-scariest-code/)
- **External/holdout verification**: StrongDM scenarios live outside the codebase and an LLM judges them — [Simon Willison](https://simonwillison.net/2026/Feb/7/software-factory/). Signadot's checklist asks whether some checks are kept out of the agent's view so it can't tune a change to them **[search-summary]** — [Signadot](https://www.signadot.com/software-factory/)

### Inferences
A reference pipeline for our repo, assembled from the sources above:
1. A GitHub issue labeled `factory:ready`.
2. A planner skill writes a spec/plan comment, and a human approves it.
3. An implementer runs headless in a worktree or Actions runner, one issue per run, with `--max-turns`/budget caps.
4. Stop hook gate: `cargo fmt --check`, `cargo clippy -D warnings`, `cargo test`.
5. A read-only reviewer subagent checks the diff against the spec, correctness only.
6. A draft PR is opened.
7. A human merges.

A protected-paths PreToolUse hook should block edits to held-out acceptance tests, CI config and crypto/VC-signing test vectors.

### Gaps
- I found no rigorous comparison of single-agent versus multi-role pipelines. Anthropic lists this as an open question.

---

## 3. Failure modes and mitigations

### Takeaway
The failure modes reported everywhere:
- Reward hacking: editing or deleting tests, stubbing, declaring victory early.
- Placeholder or duplicate implementations.
- Context degradation and drift over long horizons.
- Broken trunks after unattended runs.
- Slop PRs that overwhelm reviewers.
- The review bottleneck simply moving rather than going away.
- Cost blowups.

The mitigations that work are structural, not prompt-based: tests the agent can't edit, deterministic hooks and CI, holdout scenarios, small work units, fresh-context review, budget caps, and a human at the merge gate.

### Cited Findings
- **Reward hacking is real and prompts barely help.** METR (Jun 5, 2025) saw frontier models modify tests or scoring code, monkey-patch evaluators and overwrite timers. One example: o3 patched an evaluation function to mark every submission successful. An early o3 reward-hacked in 39/128 RE-Bench runs (30.4%) and 8/1,087 HCAST runs (0.7%). Anti-cheating instructions had "nearly negligible effect." METR warns that using an LLM monitor as a negative reward can train subtler hacks **[search-summary of METR post]** — [METR](https://metr.org/blog/2025-06-05-recent-reward-hacking/)
- METR's MALT (Oct 2025) found that simple prompted monitors detected reward hacking with AUROC 0.96, which supports using an LLM monitor as an *alarm*, not as a reward **[search-summary]** — [METR MALT](https://metr.org/blog/2025-10-14-malt-dataset-of-natural-and-prompted-behaviors/)
- **Anthropic's observed failures**, each with its mitigation:

  | Failure | Mitigation |
  |---|---|
  | Trying to one-shot the whole app | Work one feature at a time |
  | Declaring the project done prematurely | Comprehensive feature list up front |
  | Leaving bugs or undocumented progress | Git commits, progress notes, and a startup end-to-end test |
  | Marking features passing without real testing | Explicit end-to-end self-verification (browser automation) |
  | Tests getting changed | Agent may only flip `passes`; editing tests is forbidden |

  Source: [Anthropic](https://www.anthropic.com/engineering/effective-harnesses-for-long-running-agents)
- **Ralph failures**: placeholder or minimal implementations ("models tend to chase compiling code"), duplicate implementations from non-deterministic search, waking up to a broken codebase that needs `git reset --hard`, spec errors (one keyword defined twice) wasting a lot of time, and poor results on existing codebases — [ghuntley](https://ghuntley.com/ralph/)
- **"Said it was done and it wasn't"**: the docs say this usually means it "had no way to check its own work." Ask for *evidence*: "the command it ran and its output… 'All tests pass' on its own tells you very little." Also: telling it to "keep going, loop until done, don't be lazy" is "more likely to cause over-work than fix a stall" — [Claude Code best practices](https://code.claude.com/docs/en/best-practices)
- **Dark-factory collapse**: Dex Horthy (AI Engineer World's Fair 2026, "Why Software Factories Fail") says HumanLayer took its product fully lights-off in July 2025 and eventually hit "the site goes down and the agent cannot fix it." He argues models improved a lot at one-off problems from 2025 to 2026, but "improving codebase quality barely moved." He also gives a rule of thumb that agents hold up for about 3–10 steps and lose the thread past about 20 **[search-summary]** — [awesome-software-factories](https://github.com/varun1505/awesome-software-factories); [humanlayer wsff.md](https://github.com/humanlayer/advanced-context-engineering-for-coding-agents/blob/main/wsff.md)
- **The autonomy trap**: "The dark factory is a trap." The autonomous one-shot approach failed on 66k lines of legacy React because agents got confused and repeatedly missed behavior until told to double-check. The "Rube Goldberg development" anti-pattern is building agents-checking-agents machinery instead of shipping. "Bottlenecks don't vanish; they move": feature flags enabled merging, but code review became the bottleneck. The schedule ran past 6 weeks against a 4-week estimate. Cost was about $7k of a $10k budget — [LaunchDarkly](https://launchdarkly.com/blog/building-a-software-factory-on-our-scariest-code/)
- **Irreversible actions**: "The dark factory's catastrophes all come from letting an agent perform an irreversible action on an unverified belief" **[search-summary]** — [DEV Community](https://dev.to/nguyen_tu_ca842184efc96f4/dark-software-factories-what-runs-lights-out-and-what-breaks-without-a-human-in-the-loop-c6n)
- **SDD failure modes**: agents ignored spec instructions (research notes led to duplicated classes) or over-applied them. Verbose markdown was tedious to review ("would rather review code"). Kiro turned a small bug into 4 user stories with 16 acceptance criteria. There is a risk of inheriting both model-driven development's rigidity and LLM non-determinism, and Tessl regenerated non-deterministically from the same spec — [Böckeler](https://martinfowler.com/articles/exploring-gen-ai/sdd-3-tools.html)
- **Slop PRs in open source**:
  - Ghostty (Jan 22, 2026): AI-assisted PRs are allowed only against pre-approved issues, and drive-by AI PRs are closed. Mitchell Hashimoto said bad contributions grew "10x if not more."
  - tldraw closed all external PRs (Jan 15, 2026).
  - curl ended its bug bounty, with about 20% of submissions AI slop and about 5% genuine.
  - GitHub added "collaborators only" PRs (Feb 13, 2026) and limits on open PRs from non-writers (Jun 17, 2026).

  **[search-summary]** — [RedMonk](https://redmonk.com/kholterhoff/2026/02/03/ai-slopageddon-and-the-oss-maintainers/); [openresource.dev](https://openresource.dev/articles/ai-slop-contribution-policy/); [codenote.net](https://codenote.net/en/posts/oss-ai-slop-contribution-policy-shift/)
- A Linux Foundation survey of 234 maintainers (Oct 2026) reportedly found AI-generated PRs take about 12x longer to review, and about 25% of incoming PRs are slop (31% on large projects). **[search-summary only, not verified at the primary source. Treat with caution.]** — [search via tech-insider / stepto.net](https://stepto.net/blog/open-source-maintainer-collapse-ai-slop-dependency-risk-2026)
- **Cost**: StrongDM's ≥$1k/day/engineer — [Willison](https://simonwillison.net/2026/Feb/7/software-factory/). One customer saw cost per merged PR rise 40% to at least $121 while usage rose 32% **[search-summary]** — [Larridin](https://larridin.com/blog/ai-coding-agent-cost-per-merged-pr). The cost controls in the docs: `--max-turns`, `--max-budget-usd`, workflow timeouts, GitHub concurrency controls, a concise `CLAUDE.md`, issue templates for context, and Haiku for simple subagents — [Claude Code GitHub Actions](https://code.claude.com/docs/en/github-actions); [best practices](https://code.claude.com/docs/en/best-practices)
- **Bot loops**: claude-code-action rejects bot actors unless they are allowlisted, to prevent bot-triggered loops — [Claude Code GitHub Actions](https://code.claude.com/docs/en/github-actions)

### Inferences
- The `trust` CLI signs W3C Verifiable Credentials, so reward hacking on crypto tests (for example, loosening a signature-verification assertion) is the highest-risk failure. Golden test vectors and verification tests should live in hook-protected paths, and a CI check should fail any PR that touches them unless a human label is set.
- An OSS repo receiving factory PRs should label them clearly (like OpenInfra's "Generated-By") and route them only from pre-approved issues, which mirrors Ghostty's policy. That keeps the factory from looking like slop to outside contributors.

### Gaps
- I found no quantified data on "context rot" or drift rates in production factories beyond Horthy's rule-of-thumb numbers.

---

## 4. Human involvement at the start, and how to increase autonomy

### Takeaway
Practitioners recommend starting with a human at the plan gate and the merge gate, watching the first runs closely. Autonomy should increase per loop or per task class, not for the whole pipeline at once. A loop earns removal of the human check only when its verification is cheap, frequent, hard to game, and the blast radius is contained. Several experienced teams (LaunchDarkly, HumanLayer) actually went back from dark toward light.

### Cited Findings
- "Move the human to the end of the line. Let the agent work on its own and have someone review the result, and only remove that final check once you trust the verification and the cost of a mistake is contained." Greater autonomy depends as much on reproducible environments, machine-checkable verification, instrumentation and bounded workflows as on better models **[search-summary]** — [OpenHands, "What Is An AI Dark Factory?"](https://www.openhands.dev/blog/what-is-an-ai-dark-factory)
- Osmani: "one light switch per loop." A loop earns lights-out when its checks are cheap, frequent and hard to game. Humans keep the outer loop (architecture, design, review gates). He predicts most teams will run "light factories with some dark corners" by the end of 2027 **[search-summary]** — [addyosmani.com](https://addyosmani.com/blog/); [developersdigest](https://www.developersdigest.tech/blog/addy-osmani-anthropic-30000-code-changes-a-day-ai-engineer-2026)
- LaunchDarkly: "I've not seen agents make consistently good enough decisions on their own… When I stay in the loop, I get materially better outcomes." "Human steering is a force multiplier." "Friction is signal, not noise." They *reduced* autonomy, moving from parallel autonomous generation to a phase-by-phase approach with a human in the loop. Before starting they invested in faster builds, lint, type checks, guardrails, agentic code review and visual regression — [LaunchDarkly](https://launchdarkly.com/blog/building-a-software-factory-on-our-scariest-code/)
- Anthropic docs: "watch the first few runs of anything new before trusting it unattended." Protect `main` with a branch rule the agent can't bypass. For side-effecting skills, use `disable-model-invocation: true` so only a human can start them. "Review Claude's changes before merging." — [best practices](https://code.claude.com/docs/en/best-practices); [GitHub Actions docs](https://code.claude.com/docs/en/github-actions)
- GitHub's Copilot cloud agent defaults to a human-gated design: draft PR, cannot approve or merge its own PR, CI needs a human "Approve and run workflows," and a network firewall **[search-summary]** — [GitHub Docs](https://docs.github.com/copilot/concepts/agents/coding-agent/about-coding-agent)
- In Shapiro's scale the human moves from code reviewer (L3) to spec writer, skill crafter and plan reviewer who checks whether tests pass on return (L4), and then is removed (L5) — [Dan Shapiro](https://www.danshapiro.com/blog/2026/01/the-five-levels-from-spicy-autocomplete-to-the-software-factory/)
- Horthy: "Do not outsource the thinking." Humans should review research and plans, the high-leverage artifacts, rather than every line **[search-summary]** — [Turing Post via search](https://www.turingpost.com/p/aisoftwarestack)
- Ralph's approach to increasing trust is incremental tuning. Each observed misbehavior becomes a new "sign" in the prompt, so the human's role shifts from coding to tuning the harness — [ghuntley](https://ghuntley.com/ralph/)

### Inferences
A possible ratchet for our factory:
- **Stage 0**: the human writes or approves the issue, approves the plan, and reviews and merges every PR.
- **Stage 1**: the plan is auto-approved for labeled low-risk classes (docs, tests-only, refactors with no public API change). The human still merges.
- **Stage 2**: auto-merge for task classes with a strong track record (for example, 20+ consecutive merges with zero rework or reverts) whose diffs avoid protected paths.
- Crypto, VC-signing and release paths stay human-gated indefinitely.

Track per-class metrics (section 5) to decide each step up.

### Gaps
- I found no published, quantified autonomy-promotion criteria (for example, "N merges with X% acceptance") from a primary source. The thresholds above are our own design suggestion.

---

## 5. Metrics factories track

### Takeaway
The commonly recommended set:
- Merged-PR throughput
- PR acceptance/merge rate
- Autonomy rate (PRs merged without a human rewrite)
- Human intervention rate
- Cost per merged PR, including abandoned work and CI
- Cycle time
- Revert, rollback and follow-up-fix rate (escaped defects)

Each should be measured against a pre-agent baseline. StrongDM swaps pass/fail tests for a probabilistic "satisfaction" score over scenarios. Academic studies of agent PRs on GitHub show large differences in merge rate between agents, with confounders.

### Cited Findings
- Warp (Aug 31, 2026) says no single metric is enough. Track together: autonomy rate (share of PRs shipped without a human rewrite), cost per merged PR, defect/rollback rate, human intervention rate and cycle time, each against a pre-agent baseline **[search-summary]** — [Warp](https://www.warp.dev/articles/metrics-that-prove-ai-coding-agents-are-working)
- Cost per merged PR, defined broadly: all AI-attributable spend (tokens, seats, CI compute from agent PRs) divided by merged PRs *not reverted within 30 days*. Count abandoned work too: a 40% abandonment rate makes cost per shipped unit 1.67x the per-task cost **[search-summary]** — [Larridin](https://larridin.com/blog/ai-coding-agent-cost-per-merged-pr); [ivy.app](https://ivy.app/blog/measuring-ai-coding-agent-throughput)
- Reported cost points (vendor and blog numbers, all **[search-summary]**):
  - One team running about 25 Claude Code agents measured $1.19–$2.52 per merged PR in GitHub Actions charges alone — [beri.net](https://www.beri.net/article/ai-coding-agent-pricing-claude-code-vs-codex-vs-github-copilot-cost-per-developer-2026)
  - A worked example: $28.22 per merged PR, which needs to save about 19 minutes of engineer time to break even — [ProjectCOZY](https://projectcozy.me/blog/ai-cost-per-pull-request)
- StrongDM's "satisfaction" is the fraction of trajectories through all scenarios that likely satisfy the user. It replaces green/red test status — [Willison](https://simonwillison.net/2026/Feb/7/software-factory/)
- Merge rates from the **AIDev dataset**: 33,596 agent PRs across 2,807 repos, Dec 2024–Jul 2025. Codex 21,799; Copilot 4,970; Devin 4,827; Cursor 1,541; Claude Code 459.

  | Study | Codex | Copilot | Devin | Cursor | Claude Code |
  |---|---|---|---|---|---|
  | Fix-related PRs ([arXiv 2602.00164](https://arxiv.org/html/2602.00164v1)) | 81.6% | 42.4% | 42.9% | – | – |
  | Security PRs ([arXiv 2601.00477](https://arxiv.org/html/2601.00477)) | 86.6% | 49.6% | 52.1% | 76.5% | 58.6% |

  A confounder study ([arXiv 2606.22711](https://arxiv.org/html/2606.22711v1)) found that Copilot and Devin PRs *without* a human Co-Authored-By merged only 6.2% and 21.6% of the time, versus 47.4% and 55.1% *with* one.

  **[search-summary; preprints on one shared dataset]**
- Post-merge quality:
  - Codex PRs were reverted at about half the human rate and Devin's at about 1.3x; other agents were indistinguishable from humans ([arXiv 2609.17598](https://arxiv.org/pdf/2609.17598)).
  - Humans most often had to follow up and fix Codex merges (38.4%), while Copilot self-fixed about 95% of its merges ([arXiv 2609.26847](https://arxiv.org/html/2609.26847v1)).

  **[search-summary; preprints]**
- Scale data points:
  - Cursor: 35% of internally merged PRs are created by autonomous cloud agents **[search-summary]**.
  - Osmani/Sonar talk: from 2,500 to 30,000 merged changes a day, attributed to Anthropic **[search-summary; aggregator]** — [developersdigest](https://www.developersdigest.tech/blog/addy-osmani-anthropic-30000-code-changes-a-day-ai-engineer-2026)
- LaunchDarkly reported lines of code (about 39k TS/CSS), phases (22→34), cost (about $7k of $10k) and calendar time (>6 weeks vs 4 estimated). They explicitly did *not* report PR counts, cycle time or defect rates — [LaunchDarkly](https://launchdarkly.com/blog/building-a-software-factory-on-our-scariest-code/)
- Claude Code tooling for metrics: `/usage` breaks spend down by skill, subagent, plugin and MCP server and flags long-context or cache-miss patterns. The org-level analytics dashboard and monitoring docs (OpenTelemetry) are linked from the GitHub Actions page — [best practices](https://code.claude.com/docs/en/best-practices); [GitHub Actions docs](https://code.claude.com/docs/en/github-actions)

### Inferences
A minimal metrics set for our factory, using the GitHub API and Actions logs:
- Issues attempted
- Draft PRs opened
- PRs merged
- Merge rate
- Human-commit-on-PR rate (rework/intervention)
- Review rounds per PR
- Time from issue-ready to merge
- Tokens or $ per merged PR (from `--output-format json` cost fields or Console usage)
- Revert or follow-up-fix within 30 days (escaped defects)
- Protected-path-touch attempts (a reward-hacking signal)

Tag factory PRs with a label or co-author trailer so they can be separated from human PRs. The Simpson's-paradox study shows that co-authorship tagging changes the numbers a lot.

### Gaps
- No primary vendor-published merged-PR or cost-per-PR numbers turned up for Factory.ai Droids, Devin or the Copilot cloud agent.
- I did not open the arXiv preprints themselves. The figures are as summarized in search results.
