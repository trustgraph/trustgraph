#!/usr/bin/env -S uv run --script
"""aos-issues.py — which open issues are being worked on, and which are free.

    aos-issues.py            the active set: every open issue an open PR links
    aos-issues.py --free     the rest: board.py candidates, then the untriaged

Lines, by priority then issue number:

    ACTIVE|<issue>|<priority>|pr=<n>|draft|ready|lane=<x>|by=<signature>|<title>
    UNLINKED|<issue>|<priority>|pr=<n>|<title>
    ASSIGNED|<issue>|<priority>|<assignees>|<title>
    UNTRIAGED|<issue>|<title>                       (--free only)

The machine record of "taken" is the PR body: an open PR that names the issue
with Closes, Fixes, Resolves or Refs (board_core.REFS). `board.py candidates`
reads the same record, so the two never disagree. `by=` is the signature on the
issue's newest `issue-claim` tag for that PR, because every seat shares one
forge login. It is `none` for a PR opened by hand.

UNLINKED is an open issue named as `#N` in the body of a PR that links no
open issue, such as a batch placeholder. Nothing counts that issue as taken. If the PR does
work on it, link it with aos-claim-issue.py --pr. ASSIGNED is an assigned
issue that no PR links: a hint, not a claim, since the assignee is the shared
login.

Exit 0 is an answer; exit 2 is INSTRUMENT (a read failed).
"""

from __future__ import annotations

import argparse
import re
import sys

import board
from board_core import (
    NOT_NEW,
    Instrument,
    by_priority,
    claimant,
    open_issues,
    open_prs,
    priority,
)

BARE = re.compile(r"(?<![\w/])#(\d+)\b")


def cmd_active() -> int:
    issues = {i["number"]: i for i in open_issues()}
    prs = open_prs()
    rows: list[tuple[str, int, int, str]] = []
    linked: set[int] = set()
    for pr in prs:
        for n in pr["refs"] & issues.keys():
            linked.add(n)
            state = "draft" if pr["isDraft"] else "ready"
            by = claimant(n, pr["number"])
            rows.append(("ACTIVE", n, pr["number"], f"{state}|lane={pr['lane']}|by={by}|"))
    # A PR that links an open issue names others as examples; only a PR that
    # links none, like a batch placeholder, hints at work. A mixed batch shows
    # no hint for its bare issues until its --pr step links them.
    for pr in (p for p in prs if not p["refs"] & issues.keys()):
        named = {int(n) for n in BARE.findall(pr.get("body") or "")}
        for n in (named - linked) & issues.keys():
            rows.append(("UNLINKED", n, pr["number"], ""))
    order = {i["number"]: k for k, i in enumerate(by_priority(list(issues.values())))}
    for kind, n, pr_n, rest in sorted(rows, key=lambda r: (order[r[1]], r[2], r[0])):
        i = issues[n]
        print(f"{kind}|{n}|{priority(i['names'])}|pr={pr_n}|{rest}{i['title']}")
    for i in by_priority([i for i in issues.values() if i["assignees"] and i["number"] not in linked]):
        who = ",".join(a["login"] for a in i["assignees"])
        print(f"ASSIGNED|{i['number']}|{priority(i['names'])}|{who}|{i['title']}")
    return 0


def cmd_free() -> int:
    code = board.cmd_candidates(None, hints=False)
    taken = {n for pr in open_prs() for n in pr["refs"]}
    for i in sorted(open_issues(), key=lambda r: r["number"]):
        if priority(i["names"]) == "none" and not (i["names"] & NOT_NEW) and i["number"] not in taken:
            print(f"UNTRIAGED|{i['number']}|{i['title']}")
    return code


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(prog="aos-issues.py", description=__doc__.split("\n\n")[0])
    ap.add_argument("--free", action="store_true", help="the issues no open PR links")
    args = ap.parse_args(argv)
    try:
        return cmd_free() if args.free else cmd_active()
    except Instrument as exc:
        print(f"INSTRUMENT|{exc}")
        return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
