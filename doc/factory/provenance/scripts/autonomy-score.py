#!/usr/bin/env python3
"""Earned-autonomy score per task class, from maintainers' Trust Atoms.

Loads maintainer rating credentials into a scratch Trust Graph store, looks at
the factory through a maintainer's lens (`trust lens <maintainer> --topic
factory:<class>`), and prints each class's score and the autonomy rung it
earns under docs/autonomy-thresholds.json.

  scripts/autonomy-score.py --ratings ratings/ \\
      --factory did:key:z6Mk...factory --maintainer did:key:z6Mk...owner

What it does, in order:
  1. `trust verify` every input item; keep only valid signed credentials.
  2. Drop credentials the factory itself issued (it must not vote on itself;
     with a deep lens, factory -> sock puppet -> factory edges move the score).
  3. `trust add` the rest into a fresh TRUST_HOME (or --home).
  4. Per class: `trust lens <maintainer> --topic factory:<class> --signed-only`;
     the factory's row gives score, confidence and raters.
  5. Count rating credentials about the factory on that topic from raters the
     lens trusts (the maintainer, plus DIDs with a positive score on the topic).
  6. Rung = highest rung whose minScore and minRatings are met; `never`
     classes are always "never".

Note how `trust lens` scores (observed with trust 0.1.0): each rater counts
once, with their *latest* rating; the maintainer's own direct rating wins
outright; otherwise raters are averaged, weighted by the trust path to them.
So a maintainer's newest rating is their current verdict: one low rating
demotes a class at once. The ratings count is evidence volume, not a vote.

The output is advisory. Nothing here changes a rung; a human edits
docs/autonomy.md and, for rung 2, the branch rules.

Standard library only. Needs Trust Graph's `trust` CLI: set TRUST_BIN or put
it on PATH (careful: p11-kit also ships a `trust` binary).
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_CONFIG = ROOT / "docs" / "autonomy-thresholds.json"


class TrustCli:
    def __init__(self, binary: str, home: str):
        self.binary, self.home = binary, home

    def run(self, *args: str, stdin: str | None = None, check: bool = True) -> subprocess.CompletedProcess:
        env = dict(os.environ, TRUST_HOME=self.home)
        p = subprocess.run([self.binary, *args], input=stdin, capture_output=True, text=True, env=env)
        if check and p.returncode != 0:
            sys.exit(f"autonomy-score: `trust {' '.join(args)}` failed ({p.returncode}): {p.stderr.strip()}")
        return p

    def ndjson(self, *args: str, stdin: str | None = None, check: bool = True) -> list[dict]:
        out = self.run(*args, stdin=stdin, check=check).stdout
        return [json.loads(line) for line in out.splitlines() if line.strip()]


def find_trust(explicit: str | None) -> str:
    binary = explicit or os.environ.get("TRUST_BIN") or shutil.which("trust")
    if not binary:
        sys.exit("autonomy-score: Trust Graph `trust` CLI not found; set TRUST_BIN or install it:\n"
                 "  cargo install --locked --git https://github.com/trustgraph/trustgraph-rust-cli trustgraph-cli")
    p = subprocess.run([binary, "--version"], capture_output=True, text=True)
    if p.returncode != 0 or not p.stdout.startswith("trust "):
        sys.exit(f"autonomy-score: {binary} is not Trust Graph's `trust` (p11-kit ships one too); set TRUST_BIN")
    return binary


def input_items(paths: list[str]) -> list[str]:
    """Every JSON document in the given files / directories (*.json, *.ndjson), one per line."""
    files: list[Path] = []
    for p in map(Path, paths):
        if p.is_dir():
            files += sorted(f for f in p.rglob("*") if f.suffix in (".json", ".ndjson") and f.is_file())
        elif p.is_file():
            files.append(p)
        else:
            sys.exit(f"autonomy-score: no such file or directory: {p}")
    items: list[str] = []
    for f in files:
        text = f.read_text(encoding="utf-8").strip()
        if not text:
            continue
        try:  # a single (possibly pretty-printed) JSON document
            doc = json.loads(text)
            docs = doc if isinstance(doc, list) else [doc]
        except json.JSONDecodeError:  # NDJSON
            docs = [json.loads(line) for line in text.splitlines() if line.strip()]
        items += [json.dumps(d, ensure_ascii=False) for d in docs]
    return items


def load_ratings(trust: TrustCli, items: list[str], factory: str) -> dict:
    stats = {"inputs": len(items), "invalid": 0, "fromFactory": 0, "added": 0}
    if not items:
        return stats
    results = trust.ndjson("verify", stdin="\n".join(items) + "\n", check=False)
    if len(results) != len(items):
        sys.exit("autonomy-score: `trust verify` returned a different number of results than inputs")
    keep = []
    for item, res in zip(items, results):
        if not res.get("valid"):
            stats["invalid"] += 1
        elif res.get("issuer") == factory:
            stats["fromFactory"] += 1
        else:
            keep.append(item)
    if keep:
        added = trust.ndjson("add", stdin="\n".join(keep) + "\n")
        stats["added"] = sum(1 for a in added if a.get("added"))
    return stats


def score_class(trust: TrustCli, cfg: dict, cls: str, factory: str, maintainer: str) -> dict:
    topic = cfg.get("topicPrefix", "factory:") + cls
    lens_cfg = cfg.get("lens", {})
    args = ["lens", maintainer, "--topic", topic,
            "--depth", str(lens_cfg.get("depth", 3)), "--decay", str(lens_cfg.get("decay", 0.5))]
    if lens_cfg.get("signedOnly", True):
        args.append("--signed-only")
    rows = trust.ndjson(*args)
    row = next((r for r in rows if r.get("target") == factory), None)
    trusted = {maintainer} | {r["target"] for r in rows
                              if r.get("target", "").startswith("did:") and r["target"] != factory
                              and r.get("score", 0) > 0}
    q = ["query", "--target", factory, "--topic", topic]
    if lens_cfg.get("signedOnly", True):
        q.append("--signed-only")
    ratings = [a for a in trust.ndjson(*q) if a.get("source") in trusted]
    return {
        "class": cls,
        "topic": topic,
        "score": row["score"] if row else None,
        "confidence": row["confidence"] if row else None,
        "raters": row["raters"] if row else 0,
        "ratings": len(ratings),
    }


def rung_for(result: dict, cfg: dict) -> tuple[str | int, str]:
    if result["class"] in cfg.get("never", []):
        return "never", "never (always human)"
    rung, name = 0, "supervised"
    for r in sorted(cfg["rungs"], key=lambda r: r["rung"]):
        if (result["score"] is not None and result["score"] >= r["minScore"]
                and result["ratings"] >= r["minRatings"]):
            rung, name = r["rung"], r["name"]
    return rung, name


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--ratings", action="append", required=True,
                    help="file (JSON / NDJSON) or directory of signed rating credentials; repeatable")
    ap.add_argument("--factory", required=True, help="the factory's did:key")
    ap.add_argument("--maintainer", required=True, help="whose lens to look through (a maintainer's did:key)")
    ap.add_argument("--config", default=str(DEFAULT_CONFIG))
    ap.add_argument("--class", dest="classes", action="append",
                    help="score only these classes (default: every class in the config, then `never`)")
    ap.add_argument("--home", help="TRUST_HOME to load into (default: a fresh temp dir, deleted after)")
    ap.add_argument("--trust-bin", help="path to Trust Graph's `trust` (default: $TRUST_BIN, then PATH)")
    ap.add_argument("--json", action="store_true", help="print NDJSON, one object per class")
    args = ap.parse_args(argv)

    cfg = json.loads(Path(args.config).read_text(encoding="utf-8"))
    binary = find_trust(args.trust_bin)
    home = args.home or tempfile.mkdtemp(prefix="autonomy-score-")
    try:
        trust = TrustCli(binary, home)
        stats = load_ratings(trust, input_items(args.ratings), args.factory)
        classes = args.classes or (cfg["classes"] + cfg.get("never", []))
        results = []
        for cls in classes:
            r = score_class(trust, cfg, cls, args.factory, args.maintainer)
            r["rung"], r["rungName"] = rung_for(r, cfg)
            results.append(r)
    finally:
        if not args.home:
            shutil.rmtree(home, ignore_errors=True)

    print(f"loaded {stats['added']} rating credentials ({stats['invalid']} invalid, "
          f"{stats['fromFactory']} self-issued by the factory: skipped)", file=sys.stderr)
    if args.json:
        for r in results:
            print(json.dumps(r))
        return 0
    print(f"{'class':<14} {'score':>7} {'conf':>5} {'raters':>6} {'ratings':>7}  rung")
    for r in results:
        score = "-" if r["score"] is None else f"{r['score']:.3f}"
        conf = "-" if r["confidence"] is None else f"{r['confidence']:.2f}"
        label = r["rungName"] if r["rung"] == "never" else f"{r['rung']} {r['rungName']}"
        print(f"{r['class']:<14} {score:>7} {conf:>5} {r['raters']:>6} {r['ratings']:>7}  {label}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
