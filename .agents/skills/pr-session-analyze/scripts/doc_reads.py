#!/usr/bin/env python3
"""doc_reads.py — do seats read a cited doc whole, or only the cited section?

  doc_reads.py <digest.json> [--repo .] [--top 25]

Every Read or Bash call in the digest's sessions and subagents that names a skill file,
`docs/agents/*.md`, `docs/dev/*.md`, `docs/DEVELOPMENT.md` or `AGENTS.md` counts as one of:
whole (Read with no offset/limit, `cat`), section (Read with offset/limit, `sed -n` by
pattern or line range, head/tail), grep (grep, wc, ls), or copy (`cat` into a file, which
puts nothing in context). A whole read is "own" when the file is the seat's own skill or
the pr-protocol SKILL.md and harness.md every seat reads whole; any other whole read is
"cross": a seat that followed a cite and read the whole file. A seat whose section reads
of one file add up to COVER (80%) of the file's size read it whole in slices: those count
as whole too (the `chunked` column).

A file with many cross reads and many lines is the one to split: move the cited part to
its own reference file and cite that. Tokens are chars/4 of the tool result.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import sys
from collections import defaultdict

DOC = re.compile(
    r"((?:\.agents|\.claude)/skills/[A-Za-z0-9_./-]+\.md|docs/agents/[A-Za-z0-9_.-]+\.md"
    r"|docs/DEVELOPMENT\.md|docs/dev/[A-Za-z0-9_.-]+\.md|AGENTS\.md)"
)
COVER = 0.8
EVERY_SEAT = (".agents/skills/pr-protocol/SKILL.md", ".agents/skills/pr-protocol/references/harness.md")


def docs_in(text: str) -> set[str]:
    out = set()
    for m in DOC.findall(text or ""):
        m = re.sub(r"^.*?((?:\.agents|\.claude)/skills/|docs/|AGENTS)", r"\1", m)
        out.add(m.replace(".claude/skills/", ".agents/skills/"))
    return out


def read_kind(tool: str, inp: dict, doc: str) -> str:
    if tool == "Read":
        return "section" if ("offset" in inp or "limit" in inp) else "whole"
    name = doc.rsplit("/", 1)[-1]
    parts = [p for p in re.split(r"&&|;|\|\||\n", inp.get("command") or "") if name in p]
    t = " ".join(parts)
    if re.search(r"\bcat\b[^|]*>\s*\S", t):
        return "copy"
    if re.search(r"\b(head|tail) -", t) or re.search(r"\b(sed|awk) -n ['\"]?(/|\d+,\d+p)", t):
        return "section"
    if re.search(r"\b(grep|rg|wc|ls)\b", t):
        return "grep"
    if re.search(r"\bcat\b", t):
        return "whole"
    return "other"


def chunked_whole(section_tokens: int, file_tokens: int) -> bool:
    return file_tokens > 0 and section_tokens >= COVER * file_tokens


def is_own(role: str, doc: str) -> bool:
    return doc in EVERY_SEAT or f"/skills/{role.removeprefix('sub:')}/" in doc


def scan(digest: dict, file_tokens=lambda doc: 0) -> dict:
    stats: dict = defaultdict(lambda: defaultdict(lambda: [0, 0]))
    seats = []
    for s in digest["sessions"]:
        seats.append((s["path"], s["role"]))
        seats += [(a["path"], "sub:" + a["role"]) for a in s.get("subagents") or []]
    for path, role in seats:
        if not os.path.exists(path):
            continue
        calls, sliced = {}, defaultdict(int)
        with open(path) as fh:
            for line in fh:
                if '"tool_use"' not in line and '"tool_result"' not in line:
                    continue
                try:
                    content = (json.loads(line).get("message") or {}).get("content")
                except ValueError:
                    continue
                for b in content if isinstance(content, list) else []:
                    if not isinstance(b, dict):
                        continue
                    if b.get("type") == "tool_use" and b.get("name") in ("Read", "Bash"):
                        inp = b.get("input") or {}
                        hits = docs_in(inp.get("file_path", "") if b["name"] == "Read" else inp.get("command", ""))
                        if hits:
                            calls[b["id"]] = (b["name"], inp, hits)
                    elif b.get("type") == "tool_result" and b.get("tool_use_id") in calls:
                        tool, inp, hits = calls.pop(b["tool_use_id"])
                        c = b.get("content")
                        tok = (
                            len(
                                c
                                if isinstance(c, str)
                                else "".join(x.get("text", "") for x in c or [] if isinstance(x, dict))
                            )
                            // 4
                            // len(hits)
                        )
                        for doc in hits:
                            k = read_kind(tool, inp, doc)
                            if k == "whole":
                                k = "own" if is_own(role, doc) else "cross"
                            elif k == "section":
                                sliced[doc] += tok
                            stats[doc][k][0] += 1
                            stats[doc][k][1] += tok
        for doc, tok in sliced.items():
            if chunked_whole(tok, file_tokens(doc)):
                stats[doc]["chunked"][0] += 1
                stats[doc]["chunked"][1] += tok
    return stats


def main(argv=None) -> int:
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("digest")
    p.add_argument("--repo", default=".")
    p.add_argument("--top", type=int, default=25)
    a = p.parse_args(argv)

    def file_tokens(doc):
        try:
            return os.path.getsize(os.path.join(a.repo, doc)) // 4
        except OSError:
            return 0

    with open(a.digest) as f:
        stats = scan(json.load(f), file_tokens)

    def lines(doc):
        try:
            with open(os.path.join(a.repo, doc)) as fh:
                return sum(1 for _ in fh)
        except OSError:
            return 0

    total = {k: sum(v[k][1] for v in stats.values()) for k in ("own", "cross", "section", "chunked")}
    print(
        f"Whole reads of a seat's own files: {total['own'] / 1e6:.2f}M tokens; cross whole reads (a cite "
        f"followed by a whole read): {total['cross'] / 1e6:.2f}M; section reads: {total['section'] / 1e6:.2f}M, "
        f"of which whole files read in slices: {total['chunked'] / 1e6:.2f}M"
    )
    print("\n| doc | lines | cross whole | cross tokens | own whole | section | chunked | grep |")
    print("| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
    for doc, v in sorted(stats.items(), key=lambda kv: -kv[1]["cross"][1])[: a.top]:
        print(
            f"| {doc} | {lines(doc)} | {v['cross'][0]} | {v['cross'][1] / 1e3:.0f}k | {v['own'][0]} | "
            f"{v['section'][0]} | {v['chunked'][0]} | {v['grep'][0]} |"
        )
    return 0


if __name__ == "__main__":
    sys.exit(main())
