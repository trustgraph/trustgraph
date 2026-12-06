"""compact_payback: what each compaction cost against what its smaller context saved after it."""

from __future__ import annotations

import importlib.util
import json
import os
import subprocess
import sys
from datetime import datetime, timezone
from pathlib import Path

import pytest

SCRIPTS = Path(__file__).resolve().parents[1] / "scripts"
sys.path.insert(0, str(SCRIPTS))
_spec = importlib.util.spec_from_file_location("compact_payback", SCRIPTS / "compact_payback.py")
cp = importlib.util.module_from_spec(_spec)
# A dataclass looks its module up in sys.modules; before Python 3.14 an unregistered one is None there.
sys.modules["compact_payback"] = cp
_spec.loader.exec_module(cp)

W = cp.Weights(read=0.05, write=2.0, inp=1.0, out=5.0)
T0 = datetime(2026, 11, 18, tzinfo=timezone.utc)


def turn(mid: str, minute: float, read: int, write: int = 0, ttl: str = "1h") -> dict:
    ts = T0.timestamp() + minute * 60
    return {"type": "assistant", "timestamp": datetime.fromtimestamp(ts, timezone.utc).isoformat(),
            "promptCacheRequested": ttl,
            "message": {"id": mid, "usage": {"input_tokens": 0, "cache_creation_input_tokens": write,
                                             "cache_read_input_tokens": read, "output_tokens": 10}}}  # fmt: skip


def boundary(minute: float, pre: int, post: int, trigger: str = "manual") -> dict:
    ts = datetime.fromtimestamp(T0.timestamp() + minute * 60, timezone.utc).isoformat()
    return {"type": "system", "subtype": "compact_boundary", "timestamp": ts,
            "compactMetadata": {"trigger": trigger, "preTokens": pre, "postTokens": post}}  # fmt: skip


def test_cost_and_saving_of_one_compaction():
    entries = [turn("a", 0, 200_000), boundary(1, 200_000, 10_000),
               turn("b", 2, 20_000, write=30_000), turn("b", 2, 20_000, write=30_000),  # same id: once
               turn("c", 3, 52_000), turn("d", 4, 54_000)]  # fmt: skip
    [r] = cp.payback(entries, W)
    assert (r["pre"], r["after"], r["turns"], r["rebuilds"]) == (200_000, 50_000, 2, 0)
    # The first turn writes 30k at 2x instead of reading 200k; the summary reads 200k and writes 10k.
    assert r["cost_lo"] == pytest.approx(30_000 * 2 - 200_000 * 0.05 + 200_000 * 0.05 + 10_000 * 5)
    assert r["cost_hi"] == pytest.approx(r["cost_lo"] - 200_000 * 0.05 + 200_000 * 1.0)
    assert r["saved"] == pytest.approx(2 * 150_000 * 0.05)
    assert r["break_even"] == pytest.approx(r["cost_lo"] / (150_000 * 0.05))


def test_a_gap_past_the_ttl_saves_a_rewrite_of_the_dropped_tokens():
    entries = [boundary(0, 200_000, 10_000), turn("b", 1, 20_000, write=30_000),
               turn("c", 70, 0, write=52_000), turn("d", 71, 50_000, ttl="5m"), turn("e", 80, 50_000, ttl="5m")]
    [r] = cp.payback(entries, W)
    assert r["rebuilds"] == 2
    assert r["saved"] == pytest.approx(150_000 * 2 + 150_000 * 0.05 + 150_000 * 2)


def test_each_compaction_ends_at_the_next_and_the_window_filters():
    entries = [boundary(0, 200_000, 10_000), turn("b", 1, 50_000), turn("c", 2, 60_000),
               boundary(3, 210_000, 10_000, "auto"), turn("d", 4, 40_000), turn("e", 5, 45_000)]
    a, b = cp.payback(entries, W)
    assert (a["turns"], b["turns"], b["trigger"]) == (1, 1, "auto")
    since = datetime.fromtimestamp(T0.timestamp() + 150, timezone.utc)
    assert [r["trigger"] for r in cp.payback(entries, W, since=since)] == ["auto"]


def test_no_turn_after_a_compaction_yields_no_row():
    assert cp.payback([turn("a", 0, 100_000), boundary(1, 200_000, 10_000)], W) == []


def test_cli_prints_the_totals(tmp_path: Path):
    repo = tmp_path / "work" / "myrepo"
    repo.mkdir(parents=True)
    subprocess.run(["git", "init", "-q", str(repo)], check=True)
    proj = tmp_path / "projects" / str(repo.resolve()).replace("/", "-").replace(".", "-")
    proj.mkdir(parents=True)
    entries = [{"type": "user", "cwd": str(repo), "timestamp": T0.isoformat()}, boundary(1, 200_000, 10_000),
               turn("b", 2, 20_000, write=30_000), turn("c", 3, 52_000)]
    (proj / "s1.jsonl").write_text("\n".join(json.dumps(e) for e in entries) + "\n")
    env = {**os.environ, "CLAUDE_PROJECTS_DIR": str(tmp_path / "projects")}
    out = subprocess.run([sys.executable, str(SCRIPTS / "compact_payback.py"), "--repo", str(repo),
                          "--since", "2026-11-17T00:00Z"], env=env, capture_output=True, text=True)  # fmt: skip
    assert out.returncode == 0, out.stderr
    assert "TOTAL|compactions=1|" in out.stdout


def test_digest_weights_price_a_cache_read_as_opus_and_sonnet_5_5_do():
    spec = importlib.util.spec_from_file_location("analyze_fleet", SCRIPTS / "analyze_fleet.py")
    af = importlib.util.module_from_spec(spec)
    sys.modules.setdefault("analyze_fleet", af)
    spec.loader.exec_module(af)
    sys.path.insert(0, str(SCRIPTS))
    import cost_whatif as cw

    weights = dict(kv.split("=") for kv in af.DEFAULT_WEIGHTS.split(","))
    inp, _out, read = cw.PRICES["opus-5-5"]
    assert float(weights["cache_read"]) == pytest.approx(read / inp)
