#!/usr/bin/env python3
"""compact_payback.py — did each compaction cost less than its smaller context saved?

For each compaction (a `compact_boundary` entry) in this repo's main-session transcripts:

  cost   the first turn's cache write after it (it would have been a read of the old context),
         plus the summary call: a read of the old context and `postTokens` of output. `cost_lo`
         prices that read as a cache hit, `cost_hi` as plain input. The summary call is not in
         the transcript's usage; this is its estimate.
  saved  for each later turn, up to the next compaction: the dropped tokens (old context less
         the first turn's context) as a cache read, or as a cache write after a gap past the
         turn's TTL (the cache had expired; the bigger context would have been written again).
  break_even  turns of no-gap work that pay back `cost_lo`.

The model holds the dropped tokens fixed, and it leaves out the harness's own compaction at its
window, which the bigger context would also have reached: read `saved` as a ceiling on a long
session. Weights are relative to input; the defaults are opus-5-5 and sonnet-5-5 list price
(cost_whatif.py PRICES; a 1-hour cache write is 2x input).

Usage: compact_payback.py [--repo .] [--since ISO|24h|7d] [--until ISO] [--read 0.05] [--rows 10]
Prints `TOTAL|…` and one `TRIGGER|…` line per starter (auto = the harness, manual = a /compact),
then the worst rows by net.
"""

from __future__ import annotations

import argparse
import re
import statistics as st
import sys
from dataclasses import dataclass
from datetime import datetime, timedelta, timezone
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "pr-protocol" / "scripts"))
import aos_transcripts as tx  # noqa: E402


@dataclass(frozen=True)
class Weights:
    read: float = 0.05
    write: float = 2.0
    inp: float = 1.0
    out: float = 5.0


def _ctx(u: dict) -> int:
    return sum(u.get(k) or 0 for k in tx.USAGE[:3])


def payback(entries, w: Weights, since: datetime | None = None, until: datetime | None = None) -> list[dict]:
    """One row per compaction in [since, until) that has a turn after it."""
    seen: set = set()
    turns: list[tuple] = []  # (ts, usage, ttl seconds)
    marks: list[tuple] = []  # (index of the next turn, ts, meta)
    for e in entries:
        if e.get("type") == "system" and e.get("subtype") == "compact_boundary":
            marks.append((len(turns), tx.parse_ts(e.get("timestamp")), e.get("compactMetadata") or {}))
        elif e.get("type") == "assistant":
            msg = e.get("message") or {}
            mid = msg.get("id") or e.get("uuid")
            if mid in seen or not msg.get("usage"):
                continue
            seen.add(mid)
            ttl = tx.LONG_TTL_S if e.get("promptCacheRequested") == "1h" else tx.SHORT_TTL_S
            turns.append((tx.parse_ts(e.get("timestamp")), msg["usage"], ttl))
    rows = []
    for k, (i, ts, meta) in enumerate(marks):
        if ts is None or (since and ts < since) or (until and ts >= until) or i >= len(turns):
            continue
        end = marks[k + 1][0] if k + 1 < len(marks) else len(turns)
        after = turns[i:end]
        pre, post = meta.get("preTokens") or 0, meta.get("postTokens") or 0
        first = after[0][1]
        dropped = max(pre - _ctx(first), 0)
        write0 = (first.get("cache_creation_input_tokens") or 0) * w.write - pre * w.read
        cost_lo = write0 + pre * w.read + post * w.out
        cost_hi = write0 + pre * w.inp + post * w.out
        saved, rebuilds, prev = 0.0, 0, after[0][0]
        for t, _u, ttl in after[1:]:
            if t and prev and (t - prev).total_seconds() > ttl:
                saved += dropped * w.write
                rebuilds += 1
            else:
                saved += dropped * w.read
            prev = t or prev
        rows.append({
            "ts": ts, "trigger": str(meta.get("trigger") or "?"), "pre": pre, "post": post, "after": _ctx(first),
            "turns": len(after) - 1, "rebuilds": rebuilds, "cost_lo": cost_lo, "cost_hi": cost_hi, "saved": saved,
            "break_even": cost_lo / (dropped * w.read) if dropped else float("inf"),
        })  # fmt: skip
    return rows


def _since(value: str) -> datetime:
    m = re.fullmatch(r"(\d+)([hd])", value)
    if m:
        n = int(m.group(1))
        return datetime.now(timezone.utc) - (timedelta(hours=n) if m.group(2) == "h" else timedelta(days=n))
    ts = tx.parse_ts(value)
    if ts is None:
        raise SystemExit(f"bad --since: {value}")
    return ts


def _k(x: float) -> str:
    return f"{x / 1e3:.0f}k"


def _line(tag: str, rows: list[dict]) -> str:
    be = [r["break_even"] for r in rows if r["break_even"] != float("inf")]
    cost_lo, cost_hi, saved = (sum(r[f] for r in rows) for f in ("cost_lo", "cost_hi", "saved"))
    return (f"{tag}|compactions={len(rows)}|cost={_k(cost_lo)}-{_k(cost_hi)}|saved={_k(saved)}"
            f"|net={_k(saved - cost_hi)}..{_k(saved - cost_lo)}|losers={sum(r['saved'] < r['cost_lo'] for r in rows)}"
            f"|median_turns_after={st.median(r['turns'] for r in rows):.0f}"
            f"|median_break_even={st.median(be) if be else 0:.1f}")  # fmt: skip


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--repo", default=".")
    ap.add_argument("--since", default="7d")
    ap.add_argument("--until")
    ap.add_argument("--read", type=float, default=Weights.read, help="cache read weight (input = 1)")
    ap.add_argument("--rows", type=int, default=10)
    args = ap.parse_args(argv)
    w = Weights(read=args.read)
    since = _since(args.since)
    until = tx.parse_ts(args.until) if args.until else None
    rows = []
    for d in tx.repo_project_dirs(Path(args.repo)):
        for f in d.glob("*.jsonl"):  # main sessions; a subagent is never compacted
            if f.stat().st_mtime < since.timestamp() or b'"compact_boundary"' not in f.read_bytes():
                continue
            rows += [{**r, "session": f.stem[:8]} for r in payback(tx.iter_entries(f), w, since, until)]
    if not rows:
        print("TOTAL|compactions=0")
        return 0
    print(_line("TOTAL", rows))
    for trig in sorted({r["trigger"] for r in rows}):
        print(_line(f"TRIGGER|{trig}", [r for r in rows if r["trigger"] == trig]))
    print("\nworst by net (saved - cost_lo):")
    for r in sorted(rows, key=lambda r: r["saved"] - r["cost_lo"])[: args.rows]:
        print(f"  {r['session']} {r['trigger']:6} pre={_k(r['pre'])} after={_k(r['after'])} turns={r['turns']} "
              f"rebuilds={r['rebuilds']} cost={_k(r['cost_lo'])} saved={_k(r['saved'])} "
              f"net={_k(r['saved'] - r['cost_lo'])}")  # fmt: skip
    return 0


if __name__ == "__main__":
    sys.exit(main())
