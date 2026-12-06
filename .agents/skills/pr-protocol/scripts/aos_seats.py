"""aos_seats.py — seat context limits: read a session's context size, keep the hook's seat records.

Used by aos-seat-hook.py (the optional Claude Code hook, T3 only) and by
pr-session-analyze.

- A role skill carries its limits in its frontmatter `metadata`:
  `aos-compact-at` (the hook steers the seat to compact) and optional
  `aos-compact-max` (default 1.5 x it; with AOS_AUTO_COMPACT="on" the hook
  queues `/compact` there). A value is tokens: `200000`, `200k` or `1M`.
- A seat record is one JSON file per session under the primary checkout's
  `.aos/fleet/seats/`: the role, its limits, the last size and the last
  notice. Every write holds a lock and goes through a temp file and a rename.
- The context size is the last main-thread assistant turn's input +
  cache-read + cache-write tokens, read from the end of the transcript.
"""

from __future__ import annotations

import fcntl
import json
import os
import re
import subprocess
import sys
import time
from contextlib import contextmanager
from datetime import datetime, timezone
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import aos_env  # noqa: E402

SKILLS = Path(os.environ.get("AOS_SKILLS_DIR") or HERE.parents[1])
VERSION = 1
TAIL_BYTES = 256 * 1024
RENUDGE_TOKENS = 50_000
MAX_FACTOR = 1.5
PRUNE_DAYS = 7
# Skills that a role seat loads beside its role: never a role themselves.
NOT_ROLES = {"pr-protocol", "pr-session-report", "pr-status"}


# --- config ---------------------------------------------------------------


def config() -> dict[str, str]:
    """The fleet config: the file AOS_PR_SKILLS_ENV names, else this checkout's .aos-pr-skills.env."""
    return aos_env.config(HERE)


def expected_ttl(cfg: dict[str, str]) -> dict[str, str]:
    """`AOS_EXPECT_CACHE_TTL="main=1h sub=5m"` as {"main": "1h", "sub": "5m"}; {} when unset."""
    return dict(kv.split("=", 1) for kv in cfg.get("AOS_EXPECT_CACHE_TTL", "").split() if "=" in kv)


def tokens(value: str) -> int | None:
    """`200000`, `200k`, `1M` or `1.5M` as tokens; None when it is not one."""
    m = re.fullmatch(r"\s*(\d+(?:\.\d+)?)\s*([kKmM]?)\s*", value or "")
    if not m:
        return None
    return int(float(m.group(1)) * {"": 1, "k": 1_000, "m": 1_000_000}[m.group(2).lower()])


def auto_compact(cfg: dict[str, str]) -> bool:
    """`AOS_AUTO_COMPACT="on"`: the hook queues `/compact` at a seat's max. Off by default."""
    return cfg.get("AOS_AUTO_COMPACT", "").strip().lower() in {"on", "1", "true", "yes"}


def compact_points(skill: str, skills_dir: Path | None = None) -> tuple[int, int] | None:
    """A skill's (compact at, max) from its frontmatter metadata; None when it declares none."""
    name = skill.split(":")[-1].strip().lstrip("/")
    if not re.fullmatch(r"[a-z0-9][a-z0-9-]*", name) or name in NOT_ROLES:
        return None
    try:
        text = ((skills_dir or SKILLS) / name / "SKILL.md").read_text(encoding="utf-8")
    except OSError:
        return None
    m = re.match(r"---\n(.*?)\n---", text, re.S)
    if not m:
        return None
    front = m.group(1)

    def key(k: str) -> int | None:
        # A trailing `# comment` is YAML, and the spec's own example has one.
        hit = re.search(rf"^\s+{k}:\s*[\"']?([^\"'#\n]*?)[\"']?\s*(?:#.*)?$", front, re.M)
        return tokens(hit.group(1)) if hit else None

    at = key("aos-compact-at")
    if not at:
        return None
    mx = key("aos-compact-max")
    return at, mx if mx and mx > at else int(at * MAX_FACTOR)  # a max at or under the compact point is ignored


# --- transcripts ----------------------------------------------------------


def _ctx(usage: dict) -> int:
    return sum(usage.get(k) or 0 for k in ("input_tokens", "cache_read_input_tokens", "cache_creation_input_tokens"))


def context_size(transcript: Path, tail: int = TAIL_BYTES) -> int | None:
    """The context size at the session's last main-thread turn; None when the tail holds no turn.

    A compaction after the last turn resets it to the compaction's postTokens.
    """
    try:
        with transcript.open("rb") as f:
            f.seek(0, os.SEEK_END)
            size = f.tell()
            f.seek(max(0, size - tail))
            data = f.read()
    except OSError:
        return None
    lines = data.split(b"\n")
    if size > tail:
        lines = lines[1:]  # the first line is cut
    for raw in reversed(lines):
        if not raw.strip():
            continue
        try:
            e = json.loads(raw)
        except ValueError:
            continue
        if e.get("type") == "system" and e.get("subtype") == "compact_boundary":
            return (e.get("compactMetadata") or {}).get("postTokens") or 0
        if e.get("type") == "assistant" and not e.get("isSidechain"):
            msg = e.get("message") or {}
            # An interrupt or an API error writes a `<synthetic>` turn with all-zero usage: not a size.
            size = _ctx(msg.get("usage") or {})
            if size and msg.get("model") != "<synthetic>":
                return size
    return None


# --- records --------------------------------------------------------------


def seats_dir() -> Path:
    override = os.environ.get("AOS_SEATS_DIR")
    if override:
        d = Path(override)
    else:
        # From this script's checkout, not the caller's cwd: a seat may stand in another repo.
        fleet = subprocess.run([str(HERE / "aos-workspace.sh"), "fleet"], capture_output=True, text=True, check=True,
                               cwd=HERE)  # fmt: skip
        d = Path(fleet.stdout.strip()) / "seats"
    d.mkdir(parents=True, exist_ok=True)
    return d


def record_path(session: str, d: Path | None = None) -> Path:
    if not re.fullmatch(r"[\w-]+", session):
        raise ValueError(f"not a session id: {session!r}")
    return (d or seats_dir()) / f"{session}.json"


def load(path: Path) -> dict:
    try:
        rec = json.loads(path.read_text(encoding="utf-8"))
        return rec if isinstance(rec, dict) else {}
    except (OSError, ValueError):
        return {}


def save(path: Path, rec: dict) -> None:
    rec["v"] = VERSION
    rec["updated"] = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    tmp = path.with_suffix(f".{os.getpid()}.tmp")
    tmp.write_text(json.dumps(rec, sort_keys=True), encoding="utf-8")
    tmp.replace(path)


@contextmanager
def locked(path: Path, timeout: float = 2.0):
    """Hold the record's lock for one read-modify-write. Gives up after `timeout` (the hook fails open)."""
    lock = path.with_suffix(".lock")
    fd = os.open(lock, os.O_CREAT | os.O_RDWR, 0o644)
    try:
        deadline = time.monotonic() + timeout
        while True:
            try:
                fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
                break
            except BlockingIOError:
                if time.monotonic() > deadline:
                    raise TimeoutError(f"lock busy: {lock}") from None
                time.sleep(0.02)
        yield
    finally:
        os.close(fd)


# --- the nudge ------------------------------------------------------------


def nudge_level(rec: dict, ctx: int) -> str | None:
    """The notice due at this stop ("compact", "max"), or None. Updates rec["nudged"].

    Below the compact point it clears the last notice. A compact notice repeats
    after RENUDGE_TOKENS more growth; a max notice repeats at every stop.
    """
    at, mx = rec.get("compactAt"), rec.get("maxAt")
    if not at or ctx < at:
        rec.pop("nudged", None)
        return None
    level = "max" if ctx >= (mx or at * MAX_FACTOR) else "compact"
    prev = rec.get("nudged") or {}
    if level == "compact" and prev.get("level") == "compact" and ctx < (prev.get("at") or 0) + RENUDGE_TOKENS:
        return None
    rec["nudged"] = {"level": level, "at": ctx, "count": prev.get("count", 0) + 1}
    return level


def kt(n: int) -> str:
    return f"{round(n / 1000)}k"


AUTO_TAG = "aos-seat-hook"  # in the args of every /compact the hook sends: pr-session-analyze counts them


def compact_command(rec: dict, ctx: int) -> str:
    return (f"/compact {AUTO_TAG}: context {kt(ctx)} passed {rec.get('role')}'s max {kt(rec['maxAt'])}. "
            "Keep the role, every PR, issue and T3 thread id, the handoff path and the next step.")  # fmt: skip


def nudge_text(rec: dict, ctx: int, level: str, queued: bool = False) -> str:
    """The notice. It carries the whole method: the skill's own steps may be gone from the context."""
    role, thread = rec.get("role") or "this seat", rec["thread"]
    first = (rec.get("nudged") or {}).get("count", 1) <= 1
    head = f"Seat notice ({AUTO_TAG}): your context is {kt(ctx)}."
    if queued:
        return (f"{head} It passed the max for {role} ({kt(rec['maxAt'])}). The hook queued `/compact`; it runs "
                "when this turn ends. Write your handoff or state file now, then end your turn. "
                "Do not start new work.")  # fmt: skip
    if level == "max":
        when = (f"It passed the max for {role} ({kt(rec['maxAt'])}). Compact now. If a step is in flight "
                "(merge, dispatch, test run), finish it first.")  # fmt: skip
    else:
        when = (f"It passed the compact point for {role} ({kt(rec['compactAt'])}). Finish your current step "
                "(merge, dispatch, test run), then compact.")  # fmt: skip
    again = "" if first else " This is a repeat notice."
    return (f"{head} {when}{again} If your skill's Context step says to hand off here, do that instead. "
            "To compact:\n"
            "1. Write your handoff or state file (all the next turn needs).\n"
            f'2. Call `t3_thread_send` with `threadId: "{thread}"`, `message: "/compact"`, '
            '`mode: "queue"` (ToolSearch `select:mcp__t3-code__t3_thread_send` if not loaded), '
            f'or run `t3 thread send {thread} /compact`.\n'
            "3. End your turn. After the compaction, read your handoff and go on.")  # fmt: skip


def prune(d: Path, now: float | None = None) -> None:
    """Delete seat records not written for PRUNE_DAYS."""
    cutoff = (now or time.time()) - PRUNE_DAYS * 86400
    for p in d.glob("*.json"):
        try:
            if p.stat().st_mtime < cutoff:
                p.unlink(missing_ok=True)
                p.with_suffix(".lock").unlink(missing_ok=True)
        except OSError:
            pass
