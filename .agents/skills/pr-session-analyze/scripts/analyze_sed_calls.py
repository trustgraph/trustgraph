#!/usr/bin/env python3
"""Dump every `sed`-based Bash call in one session, in call order.

Not a summary — one block per call: tool_use id, jsonl line numbers,
approx input/output token size, response time, the command as run, and
the first few lines of what it returned. See analyze_bash_tools.py's
"sed -n" bucket for why this one's worth a close look (711 calls,
881K approx output tokens in the one session this was built against).

Edit FILTER below to change what counts as a match.
"""

import argparse
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
from _lib import collect_bash_calls, locate, print_calls  # noqa: E402

FILTER = re.compile(r"\bsed\b")


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("session", help="session id (the .jsonl filename stem)")
    ap.add_argument("--dir", type=Path, help="look for the session in this transcript dir first (default: every dir)")
    ap.add_argument("--lines", type=int, default=6, help="output lines to show per call (default 6)")
    args = ap.parse_args(argv)

    project_dir, args.session = locate(args.session, args.dir)

    calls = collect_bash_calls(project_dir, args.session)
    matches = [c for c in calls if FILTER.search(c.command)]

    print(
        f"analyze_sed_calls: {project_dir} / {args.session} — {len(matches)} of {len(calls)} bash call(s) match /sed/\n"
    )
    print_calls(matches, output_lines=args.lines)
    return 0


if __name__ == "__main__":
    sys.exit(main())
