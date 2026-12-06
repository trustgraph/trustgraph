#!/usr/bin/env python3
"""analyze_fleet.py — one repo's Claude Code sessions over a window, as a digest.

    analyze_fleet.py [--since 24h] [--until <iso>] [--repo <path>] [--write] [--top N]

Reads every transcript that ran in the repo's checkouts (the primary
checkout, its worktrees, its T3 worktrees; aos_transcripts.py says how they
are found), with each session's subagents, and prints a Markdown digest:

- totals, and per role (pr-director, pr-coordinator, ..., from the skill each
  session ran; aos_transcripts.Stats.role);
- per skill (`attributionSkill`: the tokens spent while each skill was
  active);
- cache: hit rate, cache rebuilds (a full re-send after the cache TTL), peak
  context and compactions;
- the most expensive sessions;
- tools by calls and by result size, Bash families by output size, test
  runs, and every failing tool call grouped by command;
- the repo files read most (docs, skills, references), and re-reads;
- T3 messages by mode;
- with `test-broker` on the PATH, its runs: remote runner or this machine,
  CPU minutes, remote-runner hours against the day's target, the runs it would steer off,
  and the session behind each worktree's heavy runs (broker_usage.py).

`--write` also saves `<reports>/analyze/<YYYY-MM-DDTHHMM>.md` and `.json` (aos-reports.py
dir analyze), and prints the paths. The JSON keeps every session's numbers
for a script; the Markdown is for an agent, and stays short.

Token weights: `--weights` sets the relative price of each usage field for the
"weighted" column (input-token equivalents). The default reads a cache read
as 0.1 of an input token, a cache write as 2 (the one-hour cache), and an
output token as 5. Change them when the price card changes.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import sys
from collections import Counter, defaultdict
from concurrent.futures import ProcessPoolExecutor
from datetime import datetime, timedelta, timezone
from pathlib import Path

HERE = Path(__file__).resolve().parent
PROTOCOL = HERE.parents[1] / "pr-protocol" / "scripts"
sys.path.insert(0, str(PROTOCOL))
import aos_seats as seats  # noqa: E402
import aos_env  # noqa: E402
import aos_transcripts as tx  # noqa: E402

sys.path.insert(0, str(HERE))
import broker_usage  # noqa: E402

# Relative to input, at opus-5-5 and sonnet-5-5 list price (cost_whatif.py PRICES): a cache read is 0.05x.
DEFAULT_WEIGHTS = "input=1,cache_write=2,cache_read=0.05,output=5"
FIELD_OF = {
    "input": "input_tokens",
    "cache_write": "cache_creation_input_tokens",
    "cache_read": "cache_read_input_tokens",
    "output": "output_tokens",
}
TEST_RX = re.compile(r"\bjust (test|dev-check|verify)|\bpytest\b|\bvitest\b")
# A non-zero exit that answers a question, not a failure: grep found nothing, diff found a difference.
EXPECTED_EXIT1 = {"grep", "rg", "egrep", "diff", "cmp", "test", "[", "git diff", "pgrep"}
SCRIPT_RX = re.compile(r"([\w.-]+\.(?:sh|py))\b")
WRAP_RX = re.compile(r"^(?:cd\s+\S+\s*(?:&&|;)\s*|[A-Za-z_][A-Za-z0-9_]*=\S*\s+|export\s+\S+\s*(?:&&|;)\s*)+")


def family(command: str) -> str:
    """A Bash command's family: a fleet script by name, else its first two words."""
    line = ""
    for raw in command.strip().splitlines():
        line = WRAP_RX.sub("", raw.strip()).strip()
        if line and not re.fullmatch(r"(?:export\s+)?[A-Za-z_][A-Za-z0-9_]*=\S*|cd\s+\S+", line):
            break
    m = SCRIPT_RX.search(line)
    if m and ("/scripts/" in line or line.startswith(m.group(1))):
        return m.group(1)
    words = [w for w in line.split() if not w.startswith("-")]
    if not words:
        return "(empty)"
    if words[0] in ("gh", "git", "just", "uv", "python3", "python", "npx", "pnpm") and len(words) > 1:
        return f"{words[0]} {words[1]}"
    return words[0]


HEAVY_RECIPES = "test test-all"  # the default; AOS_HEAVY_RECIPES in .aos-pr-skills.env names the repo's
HEREDOC_RX = re.compile(r"<<-?\s*'?(\w+)'?.*?\n\1\n", re.S)
TIMEOUT = r"timeout(?:\s+-[ks]\s*\S+|\s+--?[\w-]+(?:=\S+)?)*\s+\d+[smhd]?\s+"
LEAD_RX = re.compile(rf"^[({{]?\s*(?:{TIMEOUT}|env\s+|[A-Za-z_][A-Za-z0-9_]*=\S*\s+)*")
ADDOPTS_K_RX = re.compile(r"PYTEST_ADDOPTS=(?:\"[^\"]*|'[^']*|\S*)(?:^|[\s\"'=])-k\b")


def whole_suites(command: str, recipes: set[str]) -> list[str]:
    """Each recipe a command runs over a whole suite (`just test-runtime`, no paths)."""
    out = []
    text = HEREDOC_RX.sub("", command)
    # `-k` inside PYTEST_ADDOPTS narrows every recipe the command runs.
    if ADDOPTS_K_RX.search(text):
        return []

    def quoted(m: re.Match) -> str:
        # Blank a quoted string, so a `|` in a pgrep pattern splits nothing,
        # but keep a quoted path or variable as a path, and a quoted -k as -k.
        inner = m.group(0)[1:-1]
        if re.search(r"(^|\s)-k", inner):
            return "-k"
        return "q/path" if re.search(r"[/$]|\.py|::", inner) else "''"

    bare = re.sub(r"'[^']*'|\"[^\"]*\"", quoted, text)
    for raw in re.split(r"&&|\|\||;|\n|\|", bare):
        seg = LEAD_RX.sub("", raw.strip())
        m = re.match(r"just\s+([\w-]+)(.*)$", seg)
        if not m or m.group(1) not in recipes:
            continue
        rest = re.sub(r"\d*>>?&?\s*\S+|<\s*\S+", " ", m.group(2))
        if any(a.startswith("-k") for a in rest.split()):
            continue  # pytest's -k on the recipe narrows it to some tests
        args = [a for a in rest.split() if not a.startswith("-")]
        if not any("/" in a or a.startswith("$") or a.endswith((".py", ".ts")) for a in args):
            out.append(m.group(1) + (" (nightly=all)" if "NIGHTLY_ONLY=all" in raw else ""))
    return out


def fresh(path: Path, cutoff: float) -> bool:
    """A session written since the cutoff, or one whose subagent was: a parent
    with no turn in the window still owns its subagents' turns."""
    return path.stat().st_mtime >= cutoff or any(sp.stat().st_mtime >= cutoff for sp in tx.subagent_paths(path))


def weighted(usage: Counter, w: dict[str, float]) -> float:
    return sum(usage.get(FIELD_OF[k], 0) * v for k, v in w.items())


def scan(args) -> dict | None:
    path, since, until, root, heavy, wt = args
    st = tx.read_stats(Path(path), since, until)
    subs = []
    for sp in tx.subagent_paths(Path(path)):
        s = tx.read_stats(sp, since, until)
        if not s.turns:
            continue
        meta = tx.read_meta(sp)
        s.agent_type, s.description = meta.get("agentType", ""), meta.get("description", "")
        subs.append(pack(s, root, heavy, wt))
    if not st.turns and not subs:
        return None
    rec = pack(st, root, heavy, wt)
    rec["subagents"] = subs
    return rec


def pack(st: tx.Stats, root: Path, heavy: set[str], wt: str = ".claude/worktrees") -> dict:
    reads = Counter()
    for p, n in st.reads.items():
        reads[tx.repo_rel(p, root, wt)] += n
    return {
        "session": st.session,
        "path": st.path,
        "title": st.title,
        "cwd": st.cwd,
        "role": st.role(),
        "agent_type": st.agent_type,
        "description": st.description,
        "first": st.first.isoformat() if st.first else None,
        "last": st.last.isoformat() if st.last else None,
        "wall_s": st.wall_s,
        "idle_s": st.idle_s,
        "turns": st.turns,
        "usage": dict(st.usage),
        "cache_hit": st.cache_hit,
        "models": dict(st.models),
        "efforts": dict(st.efforts),
        "skills_loaded": st.skills_loaded,
        "skill_usage": {k: dict(v) for k, v in st.skill_usage.items()},
        "tools": dict(st.tools),
        "tool_result_chars": dict(st.tool_result_chars),
        "errors": st.errors,
        "bash": [(family(c), n, s, e, c[:200]) for c, n, s, e in st.bash],
        "whole_suites": [(r, s) for c, _, s, _ in st.bash for r in whole_suites(c, heavy)],
        "reads": dict(reads),
        "compactions": st.compactions,
        "compact_by": dict(st.compact_by),
        "rebuilds": st.rebuilds,
        "peak_context": st.peak_context,
        "t3_sends": dict(st.t3_sends),
        "ttl": dict(st.ttl),
    }


def seat_bars(recs: list[dict], expect: dict[str, str]) -> list[str]:
    """Peak context against each role skill's `aos-compact-at`, and cache TTL drift against AOS_EXPECT_CACHE_TTL."""
    by_role: dict[str, list[dict]] = defaultdict(list)
    for r in recs:
        by_role[r["role"]].append(r)
    rows = []
    for role, rs in sorted(by_role.items()):
        bar = seats.compact_points(role)
        if not bar:
            continue
        peaks = sorted(r["peak_context"] for r in rs)
        rows.append([role, fmt_n(bar[0]), len(rs), sum(p >= bar[0] for p in peaks), sum(p >= bar[1] for p in peaks),
                     fmt_n(peaks[len(peaks) // 2]), fmt_n(peaks[-1])])  # fmt: skip
    out = ["", "Compaction points (role skill `aos-compact-at`; max = `aos-compact-max`, else 1.5 x):", ""]
    out += (
        table(["role", "compact at", "sessions", "past it", "past max", "median peak", "max peak"], rows)
        if rows
        else ["none"]
    )
    by = Counter()
    for r in recs:
        by.update(r.get("compact_by") or {})
    out += ["", f"Compactions: {by['auto']} by the harness (its window), {by['manual'] - by['hook']} by a seat or the "
            f"director, {by['hook']} queued by the seat hook (AOS_AUTO_COMPACT)."]  # fmt: skip
    drift = Counter()
    for r in recs:
        groups = [("main", r.get("ttl") or {})] + [("sub", s.get("ttl") or {}) for s in r["subagents"]]
        for group, seen in groups:
            got = max(seen, key=seen.get) if seen else None
            if got and expect.get(group) and got != expect[group]:
                drift[(group, got)] += 1
    want = " ".join(f"{k}={v}" for k, v in sorted(expect.items())) or "unset"
    out += ["", f"Cache TTL drift against AOS_EXPECT_CACHE_TTL ({want}): "
            + (", ".join(f"{g}={t} in {n} session(s)" for (g, t), n in sorted(drift.items())) or "none") + "."]  # fmt: skip
    return out


def fmt_n(n: float) -> str:
    n = float(n)
    for unit, size in (("G", 1e9), ("M", 1e6), ("k", 1e3)):
        if abs(n) >= size:
            return f"{n / size:.1f}{unit}"
    return f"{n:.0f}"


def hours(s: float) -> str:
    return f"{s / 3600:.1f}h"


def table(head: list[str], rows: list[list], align: str | None = None) -> list[str]:
    align = align or ":" + "-" * 3 + ("|" + "---:") * (len(head) - 1)
    out = ["| " + " | ".join(head) + " |", "| " + " | ".join(align.split("|")) + " |"]
    out += ["| " + " | ".join(str(c) for c in r) + " |" for r in rows]
    return out


def digest(recs: list[dict], since, until, root: Path, w: dict[str, float], top: int,
           expect: dict[str, str] | None = None) -> list[str]:  # fmt: skip
    everyone = [r for r in recs] + [s for r in recs for s in r["subagents"]]
    tot = Counter()
    for r in everyone:
        tot.update(r["usage"])
    lines = [
        f"# Fleet digest: {root.name}",
        "",
        f"Window: {since:%Y-%m-%dT%H:%MZ} to {until:%Y-%m-%dT%H:%MZ}. "
        f"Sessions: {len(recs)}, subagents: {len(everyone) - len(recs)}. "
        f"Weights: {','.join(f'{k}={v}' for k, v in w.items())}.",
        "",
        f"Tokens: input {fmt_n(tot['input_tokens'])}, cache write {fmt_n(tot['cache_creation_input_tokens'])}, "
        f"cache read {fmt_n(tot['cache_read_input_tokens'])}, output {fmt_n(tot['output_tokens'])}; "
        f"weighted {fmt_n(weighted(tot, w))}; cache hit "
        f"{tot['cache_read_input_tokens'] / max(1, sum(tot[k] for k in tx.USAGE[:3])):.1%}.",
        "",
        "## By role",
        "",
    ]
    roles: dict[str, dict] = defaultdict(lambda: {"n": 0, "usage": Counter(), "wall": 0.0, "idle": 0.0, "comp": 0})
    for r in recs:
        key = r["role"]
        roles[key]["n"] += 1
        roles[key]["usage"].update(r["usage"])
        roles[key]["wall"] += r["wall_s"]
        roles[key]["idle"] += r["idle_s"]
        roles[key]["comp"] += len(r["compactions"])
    for s in (s for r in recs for s in r["subagents"]):
        key = "sub:" + s["role"]
        roles[key]["n"] += 1
        roles[key]["usage"].update(s["usage"])
        roles[key]["wall"] += s["wall_s"]
    rows = []
    for k, v in sorted(roles.items(), key=lambda kv: -weighted(kv[1]["usage"], w)):
        u = v["usage"]
        hit = u["cache_read_input_tokens"] / max(1, sum(u[f] for f in tx.USAGE[:3]))
        rows.append([k, v["n"], fmt_n(weighted(u, w)), fmt_n(u["output_tokens"]), f"{hit:.0%}", hours(v["wall"]),
                     hours(v["idle"]), v["comp"]])  # fmt: skip
    lines += table(["role", "n", "weighted", "output", "cache hit", "wall", "idle", "compactions"], rows)

    skills: dict[str, Counter] = defaultdict(Counter)
    for r in everyone:
        for k, v in r["skill_usage"].items():
            skills[k].update(v)
    lines += ["", "## By active skill", ""]
    rows = [[k, v["turns"], fmt_n(weighted(v, w)), fmt_n(v["output_tokens"])]
            for k, v in sorted(skills.items(), key=lambda kv: -weighted(kv[1], w))[:top]]  # fmt: skip
    lines += table(["skill", "turns", "weighted", "output"], rows)
    loads = Counter(s for r in everyone for s in r["skills_loaded"])
    lines += ["", "Skills loaded (Skill tool calls): " + ", ".join(f"{k} {n}" for k, n in loads.most_common(top))]

    lines += ["", "## Cache and context", ""]
    reb = [(r, g, t) for r in recs for g, t in r["rebuilds"]]
    reb_tok = sum(t for _, _, t in reb)
    lines.append(f"Cache rebuilds (a write of 30k+ after a gap past the TTL): {len(reb)}, {fmt_n(reb_tok)} tokens "
                 f"written (weighted {fmt_n(reb_tok * w.get('cache_write', 0))}).")  # fmt: skip
    comps = [(r, p) for r in recs for p in r["compactions"]]
    lines.append(f"Compactions: {len(comps)}; context before each: "
                 + (", ".join(fmt_n(p) for _, p in comps[:12]) or "none") + ".")  # fmt: skip
    rows = []
    for r in sorted(recs, key=lambda r: -r["peak_context"])[: min(top, 8)]:
        rows.append([r["title"][:48] or r["session"][:8], r["role"], r["session"][:8], fmt_n(r["peak_context"]),
                     len(r["compactions"]), len(r["rebuilds"]), f"{r['cache_hit']:.0%}"])  # fmt: skip
    lines += [""] + table(["session", "role", "id", "peak ctx", "compactions", "rebuilds", "cache hit"], rows)
    lines += seat_bars(recs, expect or {})

    lines += ["", "## Most expensive sessions", ""]
    rows = []
    for r in sorted(recs, key=lambda r: -(weighted(Counter(r["usage"]), w)
                                         + sum(weighted(Counter(s["usage"]), w) for s in r["subagents"])))[:top]:  # fmt: skip
        sub_w = sum(weighted(Counter(s["usage"]), w) for s in r["subagents"])
        model = max(r["models"], key=r["models"].get) if r["models"] else "?"
        effort = max(r["efforts"], key=r["efforts"].get) if r["efforts"] else "?"
        rows.append([r["title"][:48] or r["session"][:8], r["role"], r["session"][:8], r["turns"],
                     fmt_n(weighted(Counter(r["usage"]), w)), len(r["subagents"]), fmt_n(sub_w),
                     f"{model.replace('claude-', '')}:{effort}", hours(r["wall_s"])])  # fmt: skip
    lines += table(["session", "role", "id", "turns", "weighted", "subagents", "sub weighted", "model", "wall"], rows)

    calls, chars = Counter(), Counter()
    for r in everyone:
        calls.update(r["tools"])
        chars.update(r["tool_result_chars"])
    lines += ["", "## Tools", ""]
    rows = [[k, n, fmt_n(chars[k] / 4)] for k, n in calls.most_common(top)]
    lines += table(["tool", "calls", "result tokens (chars/4)"], rows)
    fam_n, fam_c, fam_err = Counter(), Counter(), Counter()
    tests = []
    for r in everyone:
        for fam, n, secs, err, cmd in r["bash"]:
            fam_n[fam] += 1
            fam_c[fam] += n
            fam_err[fam] += err
            if TEST_RX.search(cmd):
                tests.append((secs or 0, err, cmd))
    lines += ["", "Bash families by output:", ""]
    rows = [[k, fam_n[k], fmt_n(c / 4), fam_err[k]] for k, c in fam_c.most_common(top)]
    lines += table(["family", "calls", "output tokens", "errors"], rows)
    lines += ["", f"Test runs: {len(tests)}, {hours(sum(s for s, _, _ in tests))} waited in the tool call, "
              f"{sum(1 for _, e, _ in tests if e)} non-zero."]  # fmt: skip
    whole: dict[str, Counter] = defaultdict(Counter)
    whole_s: Counter = Counter()
    for r in recs:
        for who in [r] + r["subagents"]:
            role = who["role"] if who is r else "sub:" + who["role"]
            for recipe, secs in who["whole_suites"]:
                whole[recipe][role] += 1
                whole_s[recipe] += secs or 0
    if whole:
        lines += ["", "Whole-suite runs (a heavy recipe with no path; the test economy says who may run one):", ""]
        rows = [[k, sum(v.values()), ", ".join(f"{role} {n}" for role, n in v.most_common()), f"{whole_s[k] / 60:.0f}m"]
                for k, v in sorted(whole.items(), key=lambda kv: -sum(kv[1].values()))]  # fmt: skip
        lines += table(["recipe", "runs", "by role", "foreground wait"], rows, ":---|---:|:---|---:")

    errs = Counter()
    sample = {}
    for r in everyone:
        for tool, what, first, code in r["errors"]:
            fam = family(what) if tool == "Bash" else re.sub(r"[0-9a-f]{7,}|\d+", "#", first)[:60]
            if tool == "Bash" and code == 1 and fam in EXPECTED_EXIT1:
                continue
            key = (tool, fam, code if code is not None else "")
            errs[key] += 1
            sample.setdefault(key, (what[:100], first[:140]))
    lines += ["", f"## Failing tool calls ({sum(errs.values())}; exit 1 of grep, diff and the like left out)", ""]
    rows = [[t, k.replace("|", "/"), c, n, sample[(t, k, c)][1].replace("|", "/")]
            for (t, k, c), n in errs.most_common(top)]  # fmt: skip
    lines += table(["tool", "family or error", "exit", "n", "first error line"], rows, ":---|:---|---:|---:|:---")

    reads, readers, rereads = Counter(), Counter(), []
    for r in everyone:
        for p, n in r["reads"].items():
            reads[p] += n
            readers[p] += 1
            if n >= 4:
                rereads.append((n, p, r["role"]))
    repo_reads = [(p, n) for p, n in reads.most_common() if not p.startswith("/")]
    lines += ["", "## Files read most", ""]
    rows = []
    for p, n in repo_reads[:top]:
        f = root / p
        size = f.stat().st_size if f.is_file() else 0
        rows.append([p, n, readers[p], fmt_n(n * size / 4) if size else "?"])
    lines += table(["repo path", "reads", "sessions", "~tokens if read whole"], rows, ":---|---:|---:|---:")
    if rereads:
        rereads.sort(reverse=True)
        lines += ["", "Re-read 4+ times in one session: "
                  + "; ".join(f"{p} x{n} ({role})" for n, p, role in rereads[:8])]  # fmt: skip

    sends = Counter()
    for r in recs:
        sends.update(r["t3_sends"])
    if sends:
        lines += ["", "T3 messages by mode: " + ", ".join(f"{k} {n}" for k, n in sends.most_common())]
    return lines


def primary_root(start: Path) -> Path:
    out = subprocess.run(["git", "-C", str(start), "rev-parse", "--path-format=absolute", "--git-common-dir"],
                         capture_output=True, text=True, check=True)  # fmt: skip
    return Path(out.stdout.strip()).parent


def repo_dirs(repo: Path) -> tuple[Path, dict[str, str], list[Path]]:
    """The primary checkout of `repo`, the fleet config, and every transcript dir of the repo's checkouts."""
    root = primary_root(repo)
    conf = aos_env.config(HERE)
    return root, conf, tx.repo_project_dirs(root, conf.get("AOS_WORKTREE_ROOT") or ".claude/worktrees")


def main() -> int:
    ap = argparse.ArgumentParser(prog="analyze_fleet.py", description=__doc__.splitlines()[0])
    ap.add_argument("--since", default="24h", help="<n>d, <n>h, or an ISO time (default 24h)")
    ap.add_argument("--until", help="an ISO time (default now)")
    ap.add_argument("--repo", default=".", help="any checkout of the repo (default: the cwd)")
    ap.add_argument("--write", action="store_true", help="save the digest and JSON under the analyze reports")
    ap.add_argument("--top", type=int, default=15)
    ap.add_argument("--weights", default=DEFAULT_WEIGHTS)
    ap.add_argument("--jobs", type=int, default=min(8, os.cpu_count() or 2))
    ap.add_argument("--heavy", help="the just recipes that run a whole suite with no path (default: AOS_HEAVY_RECIPES)")
    a = ap.parse_args()
    now = datetime.now(timezone.utc)
    m = re.fullmatch(r"(\d+)([dh])", a.since)
    since = (
        (now - timedelta(**{"days" if m.group(2) == "d" else "hours": int(m.group(1))})) if m else tx.parse_ts(a.since)
    )
    until = tx.parse_ts(a.until) if a.until else now
    if since is None or until is None:
        print("analyze_fleet.py: --since/--until want <n>d, <n>h or an ISO time", file=sys.stderr)
        return 2
    w = {k: float(v) for k, v in (kv.split("=") for kv in a.weights.split(","))}
    if set(w) - set(FIELD_OF):
        print(f"analyze_fleet.py: --weights keys are {', '.join(FIELD_OF)}", file=sys.stderr)
        return 2
    root, conf, dirs = repo_dirs(Path(a.repo))
    heavy = set((a.heavy or conf.get("AOS_HEAVY_RECIPES") or HEAVY_RECIPES).split())
    wt = conf.get("AOS_WORKTREE_ROOT") or ".claude/worktrees"
    if not dirs:
        print(f"analyze_fleet.py: no transcript directory for {root} under {tx.projects_dir()}", file=sys.stderr)
        return 1
    files = [str(f) for d in dirs for f in d.glob("*.jsonl") if fresh(f, since.timestamp())]
    with ProcessPoolExecutor(max_workers=a.jobs) as pool:
        recs = [r for r in pool.map(scan, [(f, since, until, root, heavy, wt) for f in files], chunksize=4) if r]
    if not recs:
        print(f"analyze_fleet.py: {len(files)} transcript(s) in {len(dirs)} dir(s), none with a turn in the window")
        return 1
    meta = f"---\nkind: analyze\nrepo: {root.name}\nsince: {since:%Y-%m-%dT%H:%MZ}\nuntil: {until:%Y-%m-%dT%H:%MZ}\n---\n\n"
    expect = seats.expected_ttl(conf)
    body = digest(recs, since, until, root, w, a.top, expect) + broker_usage.section(
        root, since, until, recs, a.top, table
    )
    text = meta + "\n".join(body) + "\n"
    print(text, end="")
    if a.write:
        out = subprocess.run([str(PROTOCOL / "aos-reports.py"), "dir", "analyze"], capture_output=True, text=True,
                             cwd=root, check=True).stdout.strip()  # fmt: skip
        stem = Path(out) / f"{until:%Y-%m-%dT%H%M}"
        stem.with_suffix(".md").write_text(text, encoding="utf-8")
        payload = {"repo": root.name, "since": since.isoformat(), "until": until.isoformat(), "weights": w,
                   "sessions": recs}  # fmt: skip
        stem.with_suffix(".json").write_text(json.dumps(payload, default=str), encoding="utf-8")
        print(f"\nWROTE|{stem.with_suffix('.md')}\nWROTE|{stem.with_suffix('.json')}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
