#!/usr/bin/env python3
"""Where one session's wall-clock time went, per agent: model, tools, idle.

One row per agent (the top-level session, then each subagent it
dispatched): its wall span, the time spent waiting on the model, the time
inside tool calls by family, and the idle time between turns (a seat that
ended its turn and waited for a message). Then every test run in the
session, with its real duration — a backgrounded run is timed to the
notification that reported it done — and whether pytest ran serial.

A tool call's time includes any synchronous PostToolUse hook, so a
flat, identical median on Edit is a hook, not the edit.

Timestamps are the transcript's own, so every figure is exact wall time,
not a token estimate.
"""

import argparse
import json
import re
import statistics
import sys
from collections import Counter, defaultdict
from datetime import datetime
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
from _lib import iter_entries, locate, parse_ts, result_text  # noqa: E402

# One simple command: split on shell separators, then drop the prefixes that
# only wrap a command (env assignments, cd, timeout, time, uv run, python -m).
SEGMENT = re.compile(r"&&|\|\||[;|\n(){}]")
WRAPPER = re.compile(
    r"^(?:[A-Za-z_][A-Za-z0-9_]*=\S*\s+|cd\s+\S+\s*|timeout\s+\S+\s+|time\s+|exec\s+|env\s+"
    r"|uv\s+run(?:\s+(?:-q|--\S+(?:\s+(?!pytest\b|python)\S+)?))*\s+|(?:\S*/)?python[0-9.]*\s+-m\s+)"
)
# xdist's worker flag in any spelling; without it a hand-typed pytest runs serial.
WORKERS = re.compile(r"(?:^|\s)(?:-n\s*\S|--numprocesses[=\s]\S)")
WAIT = re.compile(r"\bsleep\b|\buntil\b|\bwhile\b")
BG_ID = re.compile(r"(?:ID: |with ID: )(\w+)")
IDLE_FLOOR = 60.0  # a gap before a user event longer than this is a seat waiting, not a tool


def test_runs(cmd: str) -> list[str]:
    """Each simple command in `cmd` that runs a suite — pytest itself or a just
    test/verify recipe — never one that only names pytest (grep, cat, echo)."""
    runs = []
    for seg in SEGMENT.split(cmd):
        seg = seg.strip()
        while (m := WRAPPER.match(seg)) and m.end():
            seg = seg[m.end() :].lstrip()
        seg = re.sub(r"^\S*/(?=pytest\b)", "", seg)  # .venv/bin/pytest
        if re.match(r"pytest\b|just\s+(?:\S+=\S+\s+)*(?:test|verify)", seg):
            runs.append(seg)
    return runs


def is_serial(cmd: str) -> bool:
    return any(r.startswith("pytest") and not WORKERS.search(r) for r in test_runs(cmd))


def runs_line(tests: list[tuple]) -> str:
    line = f"test runs: {len(tests)}, {sum(t[2] for t in tests) / 60:.0f} min"
    # A repo whose suites never run pytest gets no serial figure: it would always read 0.
    if any(r.startswith("pytest") for t in tests for r in test_runs(t[3])):
        serial = [t for t in tests if is_serial(t[3])]
        line += f"; serial hand-typed pytest: {len(serial)}, {sum(t[2] for t in serial) / 60:.0f} min"
    return line


def family(name: str, inp: dict) -> str:
    if name == "AskUserQuestion":  # the seat is waiting on the owner, not working
        return "idle"
    if name != "Bash":
        return name
    cmd = inp.get("command", "")
    if test_runs(cmd):
        return "Bash:test"
    if WAIT.search(cmd):
        return "Bash:wait"
    if re.search(r"\bgh\s", cmd):
        return "Bash:gh"
    if re.search(r"\bgit\s", cmd):
        return "Bash:git"
    return "Bash"


def one_line(entry: dict) -> str:
    content = (entry.get("message") or {}).get("content")
    if isinstance(content, str):
        return content[:140].replace("\n", " ")
    for block in content or []:
        kind = block.get("type")
        if kind == "tool_use":
            return f"{block['name']} {json.dumps(block.get('input'))[:120]}"
        if kind == "tool_result":
            return "result: " + result_text(block.get("content"))[:120].replace("\n", " ")
        if kind == "text":
            return block["text"][:140].replace("\n", " ")
    return entry.get("type", "?")


def analyze(path: Path, since: datetime | None):
    entries = [e for _, e in iter_entries(path) if parse_ts(e) and (since is None or parse_ts(e) >= since)]
    if not entries:
        return None
    pending, tool_time, tests, gaps = {}, Counter(), [], []
    durations = defaultdict(list)
    model = idle = 0.0
    prev = None
    for entry in entries:
        ts = parse_ts(entry)
        if prev is not None:
            gap = (ts - parse_ts(prev)).total_seconds()
            if entry.get("type") == "assistant":
                model += gap
            elif entry.get("type") == "user" and gap > IDLE_FLOOR and not _is_result(entry):
                idle += gap
                gaps.append((gap, parse_ts(prev), one_line(prev), one_line(entry)))
        prev = entry
        for block in (entry.get("message") or {}).get("content") or []:
            if not isinstance(block, dict):
                continue
            if block.get("type") == "tool_use":
                pending[block["id"]] = (ts, block["name"], block.get("input") or {})
            elif block.get("type") == "tool_result" and block.get("tool_use_id") in pending:
                start, name, inp = pending.pop(block["tool_use_id"])
                secs = (ts - start).total_seconds()
                fam = family(name, inp)
                if fam == "idle":
                    idle += secs
                    asked = "; ".join(q.get("question", "") for q in inp.get("questions") or [])
                    gaps.append((secs, start, f"AskUserQuestion: {asked}", one_line(entry)))
                    continue
                tool_time[fam] += secs
                durations[name].append(secs)
                if fam == "Bash:test":
                    out = result_text(block.get("content"))
                    tests.append([start, secs, inp.get("command", ""), BG_ID.search(out)])
    for run in tests:  # a backgrounded run ends at the notification naming its id
        if run[3]:
            tag = f"<task-id>{run[3].group(1)}</task-id>"
            done = next((parse_ts(e) for e in entries if parse_ts(e) > run[0] and tag in json.dumps(e)), None)
            run[3] = done is None  # unresolved: the figure is a floor
            if done:
                run[1] = (done - run[0]).total_seconds()
    span = (parse_ts(entries[-1]) - parse_ts(entries[0])).total_seconds()
    return dict(
        first=parse_ts(entries[0]),
        span=span,
        model=model,
        idle=idle,
        tools=tool_time,
        tests=tests,
        gaps=sorted(gaps, reverse=True),
        durations=durations,
    )


def _is_result(entry: dict) -> bool:
    content = (entry.get("message") or {}).get("content")
    return isinstance(content, list) and any(isinstance(b, dict) and b.get("type") == "tool_result" for b in content)


def agents(project_dir: Path, session: str):
    top = project_dir / f"{session}.jsonl"
    if not top.is_file():
        raise SystemExit(f"no such session transcript: {top}")
    yield "MAIN", top
    for path in sorted((project_dir / session).rglob("agent-*.jsonl")):
        meta = path.with_suffix("").with_suffix(".meta.json")
        desc = "?"
        if meta.is_file():
            try:
                desc = json.loads(meta.read_text()).get("description", "?")
            except (json.JSONDecodeError, OSError):
                pass
        yield desc, path


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("session", help="session id (the .jsonl filename stem)")
    ap.add_argument("--dir", type=Path, help="look for the session in this transcript dir first (default: every dir)")
    ap.add_argument("--since", help="ignore events before this UTC time, e.g. 2026-09-26T05:00")
    ap.add_argument("--agent", help="only agents whose description contains this")
    ap.add_argument("--gaps", type=int, default=0, help="print the N longest idle gaps per agent")
    args = ap.parse_args(argv)

    project_dir, args.session = locate(args.session, args.dir)
    since = datetime.fromisoformat(args.since + "+00:00") if args.since else None

    rows, tests, durations = [], [], defaultdict(list)
    for desc, path in agents(project_dir, args.session):
        if args.agent and args.agent not in desc:
            continue
        r = analyze(path, since)
        if r is None:
            continue
        rows.append((desc, r))
        tests += [(desc, *t) for t in r["tests"]]
        for name, ds in r["durations"].items():
            durations[name] += ds

    print(f"{'start':11} {'wall':>6} {'model':>6} {'tools':>6} {'idle':>6}  agent / top tool families (min)")
    for desc, r in sorted(rows, key=lambda x: x[1]["first"]):
        tools = sum(r["tools"].values())
        top = ", ".join(f"{k}={v / 60:.0f}" for k, v in r["tools"].most_common(4) if v >= 60)
        print(
            f"{r['first']:%m-%d %H:%M} {r['span'] / 60:6.0f} {r['model'] / 60:6.0f} {tools / 60:6.0f} "
            f"{r['idle'] / 60:6.0f}  {desc[:44]}  {top}"
        )
        for gap, at, before, after in r["gaps"][: args.gaps]:
            print(f"      idle {gap / 60:5.1f}m @{at:%m-%d %H:%M}  before: {before[:90]}\n{'':30}after:  {after[:90]}")

    print("\ntool latency (s): name  n  median  p90")
    for name, ds in sorted(durations.items(), key=lambda x: -sum(x[1])):
        if len(ds) >= 5:
            ds.sort()
            print(f"  {name:28} {len(ds):5} {statistics.median(ds):7.2f} {ds[int(len(ds) * 0.9)]:6.2f}")

    print("\n" + runs_line(tests))
    for desc, start, secs, cmd, floor in sorted(tests, key=lambda t: -t[2])[:15]:
        flag = "SERIAL" if is_serial(cmd) else ""
        cmd = re.sub(r"^cd \S+ && ", "", cmd).replace("\n", " ")
        print(f"  {'>=' if floor else '  '}{secs / 60:5.1f}m {flag:6} {start:%m-%d %H:%M} {desc[:28]:28} {cmd[:100]}")
    print("  (>= a backgrounded run whose completion never reached the transcript)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
