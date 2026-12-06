# Readers

Contents: Why · The profiles · Keep or fresh · The brief · Changing them.

## Why

A reader is a subagent that reads for you and answers in a few lines. A read of more than a few thousand
tokens goes to a reader: settled threads, a design record, a long PR body or thread, board history. You act
on the answer. A reader never posts, labels, launches, links, or messages a seat.

Design councils are subagents too, but not readers, and designers are seats: `references/seats.md`, "Designs".

Do routine acts yourself (labels, directives, wakes, launches). Use a subagent only for a read.

## The profiles

The state file's `readers:` line holds the current choice. Defaults:

```
readers: summary=haiku:low:fresh; check=sonnet:medium:fresh; design=opus:high:fresh
```

| profile | for | answers |
| :--- | :--- | :--- |
| `summary` | settled threads and seat liveness (`references/wake.md`, "Settled threads"), a long PR body or thread, board history | five lines or fewer per item |
| `check` | a design record against `references/seats.md`, "Designs"; a lane report's follow-ups against the open issues | pass, or what is missing, in five lines or fewer |
| `design` | a second opinion on a judgment you are unsure of | a recommendation and its reason |

You may add a profile in the same `name=model:effort:keep|fresh` shape. Models: `haiku`, `sonnet`, `opus`,
`fable`. Efforts: `low`, `medium`, `high`. Use Sonnet or above where the answer needs judgment.

## Keep or fresh

- **Fresh** (default): the `Agent` tool with `subagent_type: "general-purpose"`, the profile's `model` and
  `effort`, and `run_in_background: false`.
- **Keep**: the first use is a fresh call. Record `kept: <profile> <agentId> <ISO time of last use> <uses>;
  …`. A later use is `SendMessage` to that `agentId`; its answer arrives as a new wake.
- Keep a reader only when all hold:
  - `subagentPromptCacheTtl` is `"1h"` in `~/.claude/settings.json`, or
    `CLAUDE_CODE_SUBAGENT_PROMPT_CACHE_TTL=1h` (on the 5-minute default a kept reader costs more);
  - its last use was under 50 minutes ago;
  - its work builds on what it read before;
  - it is not a review.
- Start fresh when one fails, when you lost its id, or after about ten uses.

## The brief

Name:

1. The profile, and: "Do not post, label, launch, link or message anyone. Do not edit files."
2. What to read: thread ids, `settled-seen:`, the T3 `projectId` from the state file (a subagent's default
   project can differ), issue or PR numbers, the spec path.
3. What to skip: your own thread id; any `t3_thread_list` row with a `parentThreadId`.
4. The answer's shape, line by line, and its length limit.

## Changing them

The owner can change a profile by chat: quote it under **Owner instructions**, then rewrite `readers:`. You
may change one yourself when answers are poor or cost too much; log the change and its reason.
