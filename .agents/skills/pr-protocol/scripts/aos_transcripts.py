"""aos_transcripts.py — read this machine's Claude Code transcripts for one repo.

Shared by aos-reports.py (a session report's numbers) and pr-session-analyze's
analyze_fleet.py (the fleet digest). Read-only: it changes no transcript.

Claude Code keeps one project directory per working directory under
`~/.claude/projects/` (`CLAUDE_PROJECTS_DIR` overrides it), named by the cwd
with each `/` and `.` turned into `-`. One repo spans several: the primary
checkout, each `AOS_WORKTREE_ROOT` tree under it, and each T3 worktree
(`~/.t3/worktrees/<repo name>/<id>`). A session is `<session-id>.jsonl`; its
dispatched subagents are `<session-id>/subagents/agent-<id>.jsonl`, each with
a `.meta.json` beside it (agentType, description, model).

Claude Code writes one line per content block of an assistant message, and
every line repeats the message's `usage`. Usage is summed once per message
id, or every count reads about 1.7 times too high.
"""

from __future__ import annotations

import json
import os
import re
from collections import Counter, defaultdict
from dataclasses import dataclass, field
from datetime import datetime, timezone
from pathlib import Path

USAGE = ("input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens", "output_tokens")
# A turn that writes this many cache tokens after a gap past the cache TTL
# re-sent the whole context: a cache rebuild.
REBUILD_MIN_TOKENS = 30_000
SHORT_TTL_S = 300
LONG_TTL_S = 3600
IDLE_GAP_S = 300
# A /compact the seat hook queued: aos_seats.AUTO_TAG at the head of its args. Claude Code writes the compaction's
# boundary line first, and the `/compact` command line a few lines after it.
COMPACT_CMD = "<command-name>/compact</command-name>"
HOOK_COMPACT = "<command-args>aos-seat-hook:"

TITLE_ROLES = (
    (re.compile(r"\bPR Director\b", re.I), "pr-director"),
    (re.compile(r"\bPR Coordinator\b|\bLane\b", re.I), "pr-coordinator"),
    (re.compile(r"\bPR Designer\b|^design\b", re.I), "pr-designer"),
    (re.compile(r"^impl\b", re.I), "pr-implementer"),
    (re.compile(r"^rev\b", re.I), "pr-review-owner"),
    (re.compile(r"^merge\b", re.I), "pr-merger"),
)
DESC_ROLES = (
    (re.compile(r"\breview\b.*\bround\b|\bround \d|\bcold read", re.I), "pr-review-subagent"),
    (re.compile(r"\bmerge", re.I), "pr-merger"),
    (re.compile(r"\bimplement|\bimpl\b|\bbuild\b", re.I), "pr-implementer"),
    (re.compile(r"\breview owner|\bown(s|ing)? (the )?review", re.I), "pr-review-owner"),
)


def projects_dir() -> Path:
    return Path(os.environ.get("CLAUDE_PROJECTS_DIR") or Path.home() / ".claude" / "projects")


def slug(path: str) -> str:
    return re.sub(r"[/.]", "-", path)


def parse_ts(value) -> datetime | None:
    if not value:
        return None
    try:
        ts = datetime.fromisoformat(str(value).replace("Z", "+00:00"))
    except ValueError:
        return None
    return ts if ts.tzinfo else ts.replace(tzinfo=timezone.utc)


def repo_project_dirs(root: Path, worktree_root: str = ".claude/worktrees") -> list[Path]:
    """Every project directory whose sessions ran in this repo's checkouts.

    The primary checkout, its `worktree_root` trees, and its T3 trees. A name
    that only starts with the repo's is a subdirectory (`<repo>/docs`) or a
    sibling repo (`<repo>-old`): the slug reads both as `<repo>-…`, so the
    `cwd` its transcripts record decides.
    """
    base = projects_dir()
    if not base.is_dir():
        return []
    real = str(root.resolve())
    own = slug(real)
    trees = own + slug(f"/{worktree_root.strip('/')}/")
    t3 = slug(f"/.t3/worktrees/{root.resolve().name}/")
    out = []
    for d in sorted(base.iterdir()):
        if not d.is_dir():
            continue
        if d.name == own or d.name.startswith(trees) or t3 in d.name:
            out.append(d)
        elif d.name.startswith(own + "-") and recorded_cwd(d).startswith(real + "/"):
            out.append(d)
    return out


def recorded_cwd(project_dir: Path) -> str:
    """The cwd the first transcript in a project directory records, or ""."""
    for f in sorted(project_dir.glob("*.jsonl")):
        for n, e in enumerate(iter_entries(f)):
            if e.get("cwd"):
                return str(e["cwd"])
            if n >= 20:
                break
    return ""


def repo_rel(path: str, root: Path, worktree_root: str = ".claude/worktrees") -> str:
    """A file path as the repo names it, whatever checkout it was read in (`worktree_root`: AOS_WORKTREE_ROOT)."""
    p = path
    r = str(root.resolve()) + "/"
    # The repo's own worktree root, anchored at the primary checkout: a bare `/trees/` would also
    # match a file such as `docs/trees/guide.md`.
    trees = r + worktree_root.strip("/") + "/"
    if p.startswith(trees):
        rest = p[len(trees) :]
        return rest.split("/", 1)[1] if "/" in rest else rest
    t3 = f"/.t3/worktrees/{root.name}/"
    if t3 in p:
        rest = p.split(t3, 1)[1]
        return rest.split("/", 1)[1] if "/" in rest else rest
    return p[len(r) :] if p.startswith(r) else p


READ_CMDS = {"cat", "sed", "head", "tail", "nl", "bat", "less"}
READ_EXT = re.compile(r"\.(md|py|sh|json|jsonc|toml|ya?ml|ts|tsx|js|txt|env|cfg|ini)$")


def bash_reads(command: str) -> list[str]:
    """The files a Bash command reads whole or in part: `cat f`, `sed -n 1,80p f`, `head f`.

    A relative path after a `cd <dir>` in the same command is joined to that dir.
    """
    out = []
    here = ""
    for seg in re.split(r"&&|\|\||;|\||\n", command):
        words = seg.strip().split()
        if len(words) == 2 and words[0] == "cd" and not any(c in words[1] for c in "$`"):
            here = words[1] if words[1].startswith("/") else (f"{here}/{words[1]}" if here else words[1])
            continue
        if not words or words[0] not in READ_CMDS:
            continue
        if words[0] == "sed" and any(w.startswith("-i") for w in words):
            continue  # an in-place edit, not a read
        for w in words[1:]:
            if w.startswith((">", "1>")):
                break  # what follows is a write target: `cat > f`
            w = w.strip("'\"")
            if w.startswith("-") or any(c in w for c in "*?$<>{}()"):
                continue
            if READ_EXT.search(w):
                out.append(os.path.normpath(w if w.startswith("/") or not here else f"{here}/{w}"))
    return out


def exit_code(out: str) -> int | None:
    m = re.match(r"\s*Exit code (\d+)", out)
    return int(m.group(1)) if m else None


def first_error_line(out: str) -> str:
    lines = [ln.strip() for ln in out.splitlines() if ln.strip()]
    rest = [ln for ln in lines if not re.fullmatch(r"Exit code \d+", ln)]
    return (rest or lines or [""])[0]


def iter_entries(path: Path):
    with path.open(errors="replace") as f:
        for line in f:
            line = line.strip()
            if not line:
                continue
            try:
                yield json.loads(line)
            except json.JSONDecodeError:
                continue


def text_of(content) -> str:
    if isinstance(content, str):
        return content
    if isinstance(content, list):
        return "\n".join(b.get("text", "") for b in content if isinstance(b, dict) and b.get("type") == "text")
    return ""


@dataclass
class Stats:
    """One transcript's numbers inside a window. Sums are per message id."""

    path: str = ""
    session: str = ""
    title: str = ""
    first: datetime | None = None
    last: datetime | None = None
    turns: int = 0
    usage: Counter = field(default_factory=Counter)
    models: Counter = field(default_factory=Counter)
    efforts: Counter = field(default_factory=Counter)
    skills_loaded: list = field(default_factory=list)
    skill_usage: dict = field(default_factory=lambda: defaultdict(Counter))
    tools: Counter = field(default_factory=Counter)
    tool_result_chars: Counter = field(default_factory=Counter)
    errors: list = field(default_factory=list)  # (tool, command-or-input, first error line, exit code)
    bash: list = field(default_factory=list)  # (command, output chars, seconds or None, is_error)
    reads: Counter = field(default_factory=Counter)
    compactions: list = field(default_factory=list)  # preTokens per compaction
    # By who started it: "auto" (the harness, at its window), "manual" (a /compact: the seat, the director or
    # the seat hook), and "hook" (the /compact turns the seat hook queued, a part of "manual").
    compact_by: Counter = field(default_factory=Counter)
    rebuilds: list = field(default_factory=list)  # (gap seconds, cache tokens written)
    peak_context: int = 0
    idle_s: float = 0.0
    t3_sends: Counter = field(default_factory=Counter)  # by mode
    ttl: Counter = field(default_factory=Counter)  # turns that wrote the cache, by TTL ("1h", "5m")
    agent_type: str = ""
    description: str = ""
    cwd: str = ""

    @property
    def wall_s(self) -> float:
        return (self.last - self.first).total_seconds() if self.first and self.last else 0.0

    @property
    def cache_hit(self) -> float:
        total = sum(self.usage[k] for k in USAGE[:3])
        return self.usage["cache_read_input_tokens"] / total if total else 0.0

    def role(self) -> str:
        if self.agent_type:
            # A subagent's attributionSkill is its parent's active skill: read
            # what it loaded, then its dispatch description, first.
            for s in self.skills_loaded:
                if s.startswith("pr-") and s != "pr-protocol":
                    return s
            for rx, role in DESC_ROLES:
                if rx.search(self.description or ""):
                    return role
        if self.skill_usage:
            top = max(self.skill_usage.items(), key=lambda kv: kv[1]["output_tokens"] + kv[1]["turns"])[0]
            if top.startswith("pr-"):
                return top
        for s in self.skills_loaded:
            if s.startswith("pr-") and s != "pr-protocol":
                return s
        for rx, role in TITLE_ROLES:
            if rx.search(self.title or ""):
                return role
        dispatches = sum(n for k, n in self.tools.items() if k.endswith(("delegate_task", "t3_thread_launch")))
        if dispatches >= 3:
            return "pr-coordinator"
        for rx, role in DESC_ROLES:
            if rx.search(self.description or ""):
                return role
        return self.skills_loaded[0] if self.skills_loaded else "other"


def read_stats(path: Path, since: datetime | None = None, until: datetime | None = None) -> Stats:
    st = Stats(path=str(path), session=path.stem)
    seen: dict[str, dict] = {}
    pending: dict[str, tuple] = {}  # tool_use_id -> (name, input, ts)
    prev_turn_ts = None
    prev_ts = None
    manual_open = False  # a manual compaction seen, its /compact command line not yet
    for e in iter_entries(path):
        etype = e.get("type")
        if etype == "custom-title":
            st.title = e.get("customTitle") or st.title
            continue
        if not st.cwd and e.get("cwd"):
            st.cwd = str(e["cwd"])
        ts = parse_ts(e.get("timestamp"))
        if ts is not None and ((since and ts < since) or (until and ts >= until)):
            continue
        if ts is not None:
            st.first = st.first or ts
            if prev_ts and (ts - prev_ts).total_seconds() > IDLE_GAP_S:
                st.idle_s += (ts - prev_ts).total_seconds()
            st.last = prev_ts = ts
        if etype == "system" and e.get("subtype") == "compact_boundary":
            meta = e.get("compactMetadata") or {}
            st.compactions.append(meta.get("preTokens") or 0)
            st.compact_by[str(meta.get("trigger") or "?")] += 1
            manual_open = meta.get("trigger") == "manual"
        elif etype == "assistant":
            msg = e.get("message") or {}
            mid = msg.get("id") or e.get("uuid")
            usage = msg.get("usage") or {}
            if mid not in seen:
                seen[mid] = usage
                st.turns += 1
                st.models[msg.get("model") or "?"] += 1
                if e.get("effort"):
                    st.efforts[e["effort"]] += 1
                for k in USAGE:
                    st.usage[k] += usage.get(k) or 0
                cc = usage.get("cache_creation") or {}
                w1, w5 = cc.get("ephemeral_1h_input_tokens") or 0, cc.get("ephemeral_5m_input_tokens") or 0
                if not (w1 or w5) and usage.get("cache_creation_input_tokens"):
                    w5 = usage["cache_creation_input_tokens"]  # no breakdown: count it as 5m
                if w1 or w5:
                    st.ttl["1h" if w1 >= w5 else "5m"] += 1
                skill = e.get("attributionSkill")
                if skill:
                    su = st.skill_usage[skill]
                    su["turns"] += 1
                    for k in USAGE:
                        su[k] += usage.get(k) or 0
                ctx = sum(usage.get(k) or 0 for k in USAGE[:3])
                st.peak_context = max(st.peak_context, ctx)
                written = usage.get("cache_creation_input_tokens") or 0
                if prev_turn_ts and ts and written >= REBUILD_MIN_TOKENS:
                    gap = (ts - prev_turn_ts).total_seconds()
                    ttl = LONG_TTL_S if e.get("promptCacheRequested") == "1h" else SHORT_TTL_S
                    if gap > ttl:
                        st.rebuilds.append((gap, written))
                prev_turn_ts = ts or prev_turn_ts
            for b in msg.get("content") or []:
                if not isinstance(b, dict) or b.get("type") != "tool_use":
                    continue
                name, inp = b.get("name") or "?", b.get("input") or {}
                st.tools[name] += 1
                pending[b.get("id")] = (name, inp, ts)
                if name == "Skill":
                    st.skills_loaded.append(str(inp.get("skill") or "?"))
                elif name == "Read" and inp.get("file_path"):
                    st.reads[str(inp["file_path"])] += 1
                elif name == "Bash":
                    for f in bash_reads(str(inp.get("command") or "")):
                        st.reads[f] += 1
                elif name.endswith("t3_thread_send"):
                    st.t3_sends[str(inp.get("mode") or "default")] += 1
        elif etype == "user":
            content = (e.get("message") or {}).get("content")
            if isinstance(content, str) and COMPACT_CMD in content:
                # The command line of the compaction just before it: a tagged one is the hook's. A tagged line with
                # no compaction before it never ran, and is not counted.
                if manual_open and HOOK_COMPACT in content:
                    st.compact_by["hook"] += 1
                manual_open = False
            if not isinstance(content, list):
                continue
            for b in content:
                if not isinstance(b, dict) or b.get("type") != "tool_result":
                    continue
                name, inp, call_ts = pending.pop(b.get("tool_use_id"), ("?", {}, None))
                out = text_of(b.get("content"))
                st.tool_result_chars[name] += len(out)
                err = bool(b.get("is_error"))
                if err:
                    what = inp.get("command") or inp.get("file_path") or inp.get("skill") or ""
                    first = first_error_line(out)
                    st.errors.append((name, str(what), first[:300], exit_code(out)))
                if name == "Bash":
                    secs = (ts - call_ts).total_seconds() if ts and call_ts else None
                    st.bash.append((str(inp.get("command") or ""), len(out), secs, err))
    return st


def subagent_paths(session_path: Path) -> list[Path]:
    d = session_path.with_suffix("") / "subagents"
    return sorted(d.rglob("agent-*.jsonl")) if d.is_dir() else []


def read_meta(agent_path: Path) -> dict:
    meta = agent_path.with_suffix(".meta.json")
    try:
        return json.loads(meta.read_text())
    except (OSError, ValueError):
        return {}


def find_session(session_id: str) -> Path | None:
    base = projects_dir()
    hits = list(base.glob(f"*/{session_id}.jsonl")) if base.is_dir() else []
    return hits[0] if hits else None


def session_summary(path: Path) -> dict:
    """The numbers a session report's front matter carries, top-level and subagents."""
    st = read_stats(path)
    subs = [read_stats(p) for p in subagent_paths(path)]
    sub_usage = Counter()
    for s in subs:
        sub_usage.update(s.usage)
    return {
        "started": st.first.strftime("%Y-%m-%dT%H:%MZ") if st.first else "",
        "turns": st.turns,
        "tokens_input": st.usage["input_tokens"],
        "tokens_cache_write": st.usage["cache_creation_input_tokens"],
        "tokens_cache_read": st.usage["cache_read_input_tokens"],
        "tokens_output": st.usage["output_tokens"],
        "cache_hit": f"{st.cache_hit:.3f}",
        "peak_context": st.peak_context,
        "compactions": len(st.compactions),
        "cache_rebuilds": len(st.rebuilds),
        "subagents": len(subs),
        "subagent_tokens_output": sub_usage["output_tokens"],
        "subagent_tokens_cache_read": sub_usage["cache_read_input_tokens"],
    }
