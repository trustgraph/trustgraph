#!/usr/bin/env python3
"""Dump every Bash call that runs one of our own fleet ("aos") scripts —
`pr-*/scripts/*` (e.g. `../pr-protocol/scripts/board.py`), `.claude/scripts/*`, `pr-merge-land.sh`,
`aos-status`, etc. — in call order. Not a summary — one block per call.
See analyze_sed_calls.py for the shared format.

Edit FILTER below to change what counts as a match.
"""

import argparse
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
from _lib import collect_bash_calls, locate, print_calls  # noqa: E402

FILTER = re.compile(
    r"\bpr-[a-z-]+/scripts/|\.(?:agents|claude)/(?:skills/)?scripts/|aos-status|aos-workspace|pr-merge-land\.sh|aos-tag\.sh|pr-brief\.sh"
)


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("session", help="session id (the .jsonl filename stem)")
    ap.add_argument("--dir", type=Path, help="look for the session in this transcript dir first (default: every dir)")
    ap.add_argument("--lines", type=int, default=6, help="output lines to show per call (default 6)")
    args = ap.parse_args(argv)

    project_dir, args.session = locate(args.session, args.dir)

    calls = collect_bash_calls(project_dir, args.session)
    matches = [c for c in calls if FILTER.search(c.command)]

    print(f"analyze_aos_calls: {project_dir} / {args.session} — {len(matches)} of {len(calls)} bash call(s) match\n")
    print_calls(matches, output_lines=args.lines)
    return 0


if __name__ == "__main__":
    sys.exit(main())
