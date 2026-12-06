#!/usr/bin/env python3
"""cost_whatif.py — what a model or effort change would have cost, from a digest's JSON.

Two questions, both answered from `analyze_fleet.py --write`'s JSON (never the transcripts):

  price  <digest.json> [--swap ROLE=MODEL[:EFFORT]]... [--price MODEL=IN,OUT,READ]...
         List price of the window by role, model and effort; then, for each swap, the same
         sessions' tokens priced at the other model. A swap keeps the token counts, so it is
         fair for mechanical seats; for a seat that may take more turns on the new model,
         read it as a ceiling on the saving. `--swap pr-implementer=sonnet-5-5:medium`
         swaps only that role's medium-effort sessions. Prefix `sub:` for subagents.
  effort <digest.json> [--role pr-implementer] [--repo .] [--exclude REGEX]...
         First builds (not fix rounds) matched to their merged PR by the `PR <n>` in the
         seat's title, grouped by the PR's changed lines (docs, binaries and --exclude paths
         left out): median turns per effort at one size. Effort cannot be replayed; this
         is the closest comparison. It reads `git log --merges` on origin/main.

Prices are $ per million tokens, list price, cached 2026-11-03 (claude-api skill); a cache read the
skill does not list is 0.1x input (opus-5, sonnet-5, haiku-5-5). Override with --price. Cache
writes are 1.25x input (5-minute TTL) or 2x (1-hour), split by the session's TTL counts.
An unknown model is priced as DEFAULT_MODEL and named in the output.
"""

from __future__ import annotations

import argparse
import json
import re
import statistics as st
import subprocess
import sys

PRICES = {  # input, output, cache read
    "fable-5-2": (8.0, 40.0, 0.2),
    "opus-5-5": (4.0, 20.0, 0.2),
    "opus-5": (5.0, 25.0, 0.5),
    "sonnet-5-5": (2.0, 10.0, 0.1),
    "sonnet-5": (2.0, 10.0, 0.2),
    "haiku-5-5": (0.1, 0.5, 0.01),
}
DEFAULT_MODEL = "opus-5-5"
SIZES = [(20, 300), (300, 800), (800, 10**9)]


def model_key(model: str, unknown: set[str] | None = None) -> str:
    """The PRICES key a transcript model id maps to (longest match wins)."""
    for k in sorted(PRICES, key=len, reverse=True):
        if k in model:
            return k
    if unknown is not None and model:
        unknown.add(model)
    return DEFAULT_MODEL


def main_of(counts: dict) -> str:
    return max(counts, key=counts.get) if counts else ""


def cost(s: dict, model: str | None = None, unknown: set[str] | None = None) -> float:
    """The session's list price in $, at its own model or at `model`."""
    i, o, r = PRICES[model or model_key(main_of(s.get("models") or {}), unknown)]
    ttl = s.get("ttl") or {}
    n = sum(ttl.values())
    write = i * (1.25 * ttl.get("5m", 0) + 2 * ttl.get("1h", 0)) / n if n else i * 1.25
    u = s["usage"]
    return (
        u["input_tokens"] * i
        + u["output_tokens"] * o
        + u["cache_read_input_tokens"] * r
        + u["cache_creation_input_tokens"] * write
    ) / 1e6


def rows(digest: dict) -> list[dict]:
    """Every session and subagent; a subagent's role carries a `sub:` prefix."""
    out = []
    for s in digest["sessions"]:
        out.append(s)
        out += [dict(a, role="sub:" + a["role"]) for a in s.get("subagents") or []]
    return out


def swap(rs: list[dict], role: str, model: str, effort: str | None = None) -> tuple[int, float, float]:
    """(sessions, $ now, $ at `model`) for `role`'s sessions not already on `model`."""
    hit = [
        s
        for s in rs
        if s["role"] == role
        and model_key(main_of(s.get("models") or {})) != model
        and (effort is None or main_of(s.get("efforts") or {}) == effort)
    ]
    return len(hit), sum(cost(s) for s in hit), sum(cost(s, model) for s in hit)


def parse_swap(item: str) -> tuple[str, str, str]:
    """Split ROLE=MODEL[:EFFORT]; a leading `claude-` on the model is dropped (`claude-sonnet-5-5` = `sonnet-5-5`)."""
    role, _, target = item.partition("=")
    model, _, effort = target.partition(":")
    return role, model.removeprefix("claude-"), effort


def parse_prices(items: list[str]) -> dict:
    out = {}
    for it in items:
        name, _, vals = it.partition("=")
        parts = vals.split(",")
        if len(parts) != 3:
            sys.exit(f"--price wants MODEL=IN,OUT,READ, got: {it}")
        out[name] = tuple(float(p) for p in parts)
    return out


def pr_number(text: str) -> int | None:
    m = re.search(r"\bPR[ #-]*(\d{2,6})\b", text or "", re.I)
    return int(m.group(1)) if m else None


def is_first_build(text: str) -> bool:
    return not re.search(r"fix round|round [2-9]|conflict|merge[- ]of[- ]main|resolution|rebase", text or "", re.I)


def diff_lines(numstat: str, exclude: list[str]) -> int:
    """Changed lines in `git diff --numstat` output, less docs, binaries and excluded paths."""
    n = 0
    for line in numstat.splitlines():
        a, b, path = line.split("\t", 2)
        if a == "-" or path.endswith(".md") or any(re.search(x, path) for x in exclude):
            continue
        n += int(a) + int(b)
    return n


def buckets(builds: list[tuple[str, int, int]], sizes=SIZES) -> list:
    """Per size bucket: {effort: (n, median turns, median lines)} from (effort, turns, lines)."""
    table = []
    for lo, hi in sizes:
        cell = {}
        for e in dict.fromkeys(b[0] for b in builds):
            sel = [b for b in builds if b[0] == e and lo <= b[2] < hi]
            if sel:
                cell[e] = (len(sel), st.median(b[1] for b in sel), st.median(b[2] for b in sel))
        table.append(((lo, hi), cell))
    return table


def git(repo: str, *args: str) -> str:
    return subprocess.run(["git", "-C", repo, *args], capture_output=True, text=True, check=True).stdout


def cmd_price(a, digest) -> None:
    PRICES.update(parse_prices(a.price))
    rs, unknown = rows(digest), set()
    total = sum(cost(s, unknown=unknown) for s in rs)
    print(
        f"Window {digest.get('since')} to {digest.get('until')}: {len(rs)} sessions and subagents, "
        f"list price ${total:,.0f}"
    )
    groups: dict = {}
    for s in rs:
        k = (s["role"], model_key(main_of(s.get("models") or {})), main_of(s.get("efforts") or {}) or "?")
        g = groups.setdefault(k, [0, 0.0, 0])
        g[0] += 1
        g[1] += cost(s)
        g[2] += s.get("turns", 0)
    print("\n| role | model | effort | sessions | $ | $ per session | turns per session |")
    print("| :--- | :--- | :--- | ---: | ---: | ---: | ---: |")
    for (r, m, e), (n, c, t) in sorted(groups.items(), key=lambda kv: -kv[1][1])[: a.top]:
        print(f"| {r} | {m} | {e} | {n} | {c:,.0f} | {c / n:.2f} | {t / n:.0f} |")
    for sw in a.swap:
        role, model, effort = parse_swap(sw)
        if model not in PRICES:
            sys.exit(f"unknown model {model}: one of {', '.join(PRICES)}, or add it with --price")
        n, now, new = swap(rs, role, model, effort or None)
        pct = 100 * (now - new) / total if total else 0
        print(
            f"\nSWAP|{role}{':' + effort if effort else ''}->{model}|sessions={n}|now=${now:,.0f}|"
            f"new=${new:,.0f}|saves=${now - new:,.0f}|share={pct:.1f}%"
        )
    if unknown:
        print(f"\nNOTE|priced as {DEFAULT_MODEL}: {', '.join(sorted(unknown))}")


def cmd_effort(a, digest) -> None:
    merges = {}
    for line in git(
        a.repo, "log", a.base, "--merges", "--first-parent", f"--since={a.since}", "--format=%H %s"
    ).splitlines():
        m = re.match(r"(\w+) Merge pull request #(\d+)", line)
        if m:
            merges[int(m.group(2))] = m.group(1)
    builds = []
    for s in rows(digest):
        text = f"{s.get('title') or ''} {s.get('description') or ''}"
        if s["role"].removeprefix("sub:") != a.role or not is_first_build(text):
            continue
        pr = pr_number(text)
        if pr not in merges or model_key(main_of(s.get("models") or {})) != a.model:
            continue
        lines = diff_lines(git(a.repo, "diff", "--numstat", merges[pr] + "^1", merges[pr]), a.exclude)
        if lines >= SIZES[0][0]:
            builds.append((main_of(s.get("efforts") or {}) or "?", s.get("turns", 0), lines))
    efforts = list(dict.fromkeys(b[0] for b in builds))
    print(f"{a.role} first builds on {a.model} matched to a merged PR: {len(builds)}")
    print("\n| changed lines | " + " | ".join(f"{e}: n, turns, lines" for e in efforts) + " |")
    print("| :--- |" + " ---: |" * len(efforts))
    for (lo, hi), cell in buckets(builds):
        label = f"{lo}+" if hi >= 10**9 else f"{lo}-{hi}"
        print(
            f"| {label} | "
            + " | ".join("{}, {:.0f}, {:.0f}".format(*cell[e]) if e in cell else "-" for e in efforts)
            + " |"
        )


def main(argv=None) -> int:
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    sub = p.add_subparsers(dest="cmd", required=True)
    pp = sub.add_parser("price")
    pp.add_argument("digest")
    pp.add_argument("--swap", action="append", default=[], help="ROLE=MODEL[:EFFORT]")
    pp.add_argument("--price", action="append", default=[], help="MODEL=IN,OUT,READ ($/MTok)")
    pp.add_argument("--top", type=int, default=15)
    pe = sub.add_parser("effort")
    pe.add_argument("digest")
    pe.add_argument("--role", default="pr-implementer")
    pe.add_argument("--model", default=DEFAULT_MODEL)
    pe.add_argument("--repo", default=".")
    pe.add_argument("--base", default="origin/main")
    pe.add_argument("--since", default="21 days ago")
    pe.add_argument("--exclude", action="append", default=[], help="path regex to leave out")
    a = p.parse_args(argv)
    with open(a.digest) as f:
        digest = json.load(f)
    (cmd_price if a.cmd == "price" else cmd_effort)(a, digest)
    return 0


if __name__ == "__main__":
    sys.exit(main())
