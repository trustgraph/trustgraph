"""board_core.py — the forge reads, state files and tag parsing that board.py's
commands share. Not a command: run board.py."""

from __future__ import annotations

import contextlib
import fcntl
import json
import os
import re
import subprocess
import sys
import tempfile
from datetime import datetime, timezone
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import aos_env  # noqa: E402

PR_SWEEP = os.environ.get("AOS_PR_SWEEP_SH") or str(HERE / "pr-sweep.sh")
COLLISION = os.environ.get("AOS_COLLISION_SH") or str(HERE / "collision-matrix.sh")

LABEL = "active-board"


def _config() -> Path:
    """The file `AOS_PR_SKILLS_ENV` names, else `.aos-pr-skills.env` at this checkout's root."""
    if not os.environ.get("AOS_PR_SKILLS_ENV") and aos_env.checkout_root(HERE) is None:
        sys.exit(f"board_core: {HERE} is not inside a git checkout, so there is no .aos-pr-skills.env to read")
    return aos_env.env_file(HERE)


def repo_facts(path: Path | None = None) -> dict[str, list[str]]:
    """This repo's label sets, from its config file."""
    facts = dict(re.findall(r'^(AOS_[A-Z_]+)="([^"]*)"$', (path or _config()).read_text(encoding="utf-8"), re.M))
    return {k: v.split() for k, v in facts.items()}


_FACTS = repo_facts()
PRIORITIES = tuple(_FACTS["AOS_PRIORITIES"])
KINDS = tuple(_FACTS["AOS_KINDS"])
DESIGN = "design-wanted"
# The owner keeps this issue or PR off the board (`board.py offboard`): the
# sweep prints no line for it.
OFF_BOARD = "off-board"
# An issue carrying one of these is parked, so an absent priority is no news.
NOT_NEW = {*_FACTS["AOS_PARKED"], LABEL, OFF_BOARD}
# Labels that keep an issue off the director's candidate list: either it is
# already scheduled, or it is not the director's to schedule.
NOT_CANDIDATE = {"ready", "held", DESIGN, *NOT_NEW, *_FACTS["AOS_UNSCHEDULED"]}
# Labels that are provenance or process, never an area a lane could own.
NOT_AREA = {"ci-signoff", *_FACTS["AOS_NOT_AREA"]}

TAG = re.compile(r"^[ \t]*<!-- @aos action=(\S+) (.*?)-->", re.M)
HEARTBEAT = re.compile(r"^<!-- board heartbeat=(\S+) -->")
PREVIOUS = re.compile(r"^Previous board: #(\d+)", re.M)
T3_LINE = re.compile(r"^t3: thread=(\S+)", re.M)
FOLLOWUPS = re.compile(r"^followups:\s*(.+)$", re.M | re.I)
REFS = re.compile(r"(?i)\b(?:close[sd]?|fix(?:e[sd])?|resolve[sd]?|refs?)\b[:\s]+((?:#\d+(?:\s*(?:,|and)\s*)?)+)")
QUIET_FLAGS = {"QUIET", "WIP", "HELD"}
PLAN_HEAD = "## Plan"


class Instrument(Exception):
    pass


def now() -> datetime:
    override = os.environ.get("AOS_BOARD_NOW")
    if override:
        return datetime.fromisoformat(override.replace("Z", "+00:00"))
    return datetime.now(timezone.utc)


def iso(dt: datetime) -> str:
    return dt.astimezone(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def parse_iso(s: str) -> datetime:
    return datetime.fromisoformat(s.replace("Z", "+00:00"))


def minutes_since(s: str) -> int:
    return int((now() - parse_iso(s)).total_seconds() // 60)


def local_date(dt: datetime) -> str:
    return dt.astimezone().strftime("%Y-%m-%d")


def run(cmd: list[str], stdin: str | None = None, env: dict | None = None) -> str:
    try:
        proc = subprocess.run(cmd, input=stdin, capture_output=True, text=True, env=env)
    except FileNotFoundError as exc:
        raise Instrument(f"{cmd[0]} not found") from exc
    if proc.returncode != 0:
        raise Instrument(f"{' '.join(cmd[:3])} exit {proc.returncode}: {proc.stderr.strip()[:200]}")
    return proc.stdout


def gh(*args: str) -> str:
    return run(["gh", *args])


def gh_json(*args: str):
    out = gh(*args)
    try:
        return json.loads(out)
    except json.JSONDecodeError as exc:
        raise Instrument(f"gh {args[0]} returned no JSON") from exc


_REPO: str | None = None


def repo() -> str:
    global _REPO
    if _REPO is None:
        _REPO = (
            os.environ.get("GH_REPO") or gh("repo", "view", "--json", "nameWithOwner", "--jq", ".nameWithOwner").strip()
        )
        if not _REPO:
            raise Instrument("cannot resolve the repo")
    return _REPO


def home() -> Path:
    override = os.environ.get("AOS_BOARD_HOME")
    if override:
        path = Path(override)
    else:
        # The primary checkout, never the worktree: a pointer under a worktree
        # is reaped with the tree (same reason as aos-workspace.sh).
        common = run(["git", "rev-parse", "--path-format=absolute", "--git-common-dir"]).strip()
        path = aos_env.aos_dir(Path(common).parent)
        path.mkdir(parents=True, exist_ok=True)
        (path / ".gitignore").write_text("*\n")
    (path / "board").mkdir(parents=True, exist_ok=True)
    return path


def pointer() -> Path:
    return home() / "active-board"


@contextlib.contextmanager
def locked():
    """One writer at a time for the body, the pointer and the merge turn: a
    scheduled tick's heartbeat and a chat turn's plan both read-modify-write
    the same issue body."""
    with open(home() / "board" / "lock", "w") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        try:
            yield
        finally:
            fcntl.flock(f, fcntl.LOCK_UN)


def state_path(key: str) -> Path:
    return home() / "board" / f"state-{key}.json"


def load_state(key: str) -> dict:
    p = state_path(key)
    if p.exists():
        try:
            return json.loads(p.read_text())
        except json.JSONDecodeError:
            return {}
    return {}


def write_atomic(path: Path, text: str) -> None:
    """Write via a temp file and a rename, so a reader outside the lock (the
    sweep reads the merge turn) never sees a half-written file. The temp
    name is unique: an unlocked writer (the pointer) never races another's."""
    fd, tmp = tempfile.mkstemp(dir=path.parent, prefix=f".{path.name}.", suffix=".tmp")
    try:
        with os.fdopen(fd, "w") as f:
            f.write(text)
        os.replace(tmp, path)
    except BaseException:
        Path(tmp).unlink(missing_ok=True)
        raise


def save_state(key: str, data: dict) -> None:
    write_atomic(state_path(key), json.dumps(data, indent=1, sort_keys=True))


def lane_key(lane: str) -> str:
    agent = os.environ.get("AOS_AGENT", "")
    seat = re.sub(r"[^A-Za-z0-9-]", "-", agent.split("[", 1)[0]) or "anon"
    return f"lane-{lane}-{seat}"


# ── forge reads ──────────────────────────────────────────────────────────────


def issue(n: int) -> dict:
    return gh_json("issue", "view", str(n), "--json", "number,state,createdAt,body,title,labels")


def find_board() -> dict | None:
    """The open board: the pointer's, if it is still open, else the newest
    open one. Rewrites the pointer. More than one open board is printed on
    the BOARD line, so a half-done rotation is visible."""
    rows = gh_json("issue", "list", "--label", LABEL, "--state", "open", "--limit", "10", "--json", "number,createdAt")
    if not rows:
        return None
    p = pointer()
    text = p.read_text().strip() if p.exists() else ""
    numbers = {r["number"] for r in rows}
    pick = int(text) if text.isdigit() and int(text) in numbers else max(rows, key=lambda r: r["createdAt"])["number"]
    data = issue(pick)
    data["_open_boards"] = sorted(numbers)
    write_atomic(p, f"{pick}\n")
    return data


def comments(n: int) -> list[dict]:
    out = gh(
        "api",
        f"repos/{repo()}/issues/{n}/comments",
        "--paginate",
        "--jq",
        ".[] | {id, created_at, body}",
    )
    return [json.loads(line) for line in out.splitlines() if line.strip()]


def acts(rows: list[dict]) -> list[dict]:
    """Tagged comments, oldest first, each with its fields and visible body."""
    found = []
    for c in sorted(rows, key=lambda r: r["id"]):
        m = TAG.search(c["body"])
        if not m:
            continue
        fields = dict(kv.split("=", 1) for kv in m.group(2).split() if "=" in kv)
        lines = [ln for ln in c["body"].splitlines() if not TAG.match(ln)]
        agent = fields.get("agent", "")
        while lines and (not lines[-1].strip() or lines[-1].strip() == agent):
            lines.pop()
        while lines and not lines[0].strip():
            lines.pop(0)
        found.append(
            {
                "id": c["id"],
                "at": c["created_at"],
                "action": m.group(1),
                "fields": fields,
                "agent": agent,
                "lines": lines,
            }
        )
    return found


def claimant(issue: int, pr: int) -> str:
    """The signature on the newest issue-claim on this issue that names this PR."""
    found = [a for a in acts(comments(issue)) if a["action"] == "issue-claim" and a["fields"].get("pr") == str(pr)]
    return found[-1]["agent"] if found else "none"


def previous_board(b: dict) -> int | None:
    m = PREVIOUS.search(b.get("body") or "")
    return int(m.group(1)) if m else None


def previous_acts(b: dict) -> list[dict]:
    n = previous_board(b)
    found = acts(comments(n)) if n else []
    for a in found:
        a["_prev"] = True
    return found


def gh_pages(path: str) -> list[dict]:
    """Every row of a REST list endpoint, all pages. A failed read raises."""
    pages = gh_json("api", "--paginate", "--slurp", f"repos/{repo()}/{path}")
    if not isinstance(pages, list):
        raise Instrument(f"gh api {path} returned no pages")
    return [row for page in pages for row in page]


def open_issues() -> list[dict]:
    # The issues endpoint also lists pull requests: they carry `pull_request`.
    rows = [
        {
            "number": r["number"],
            "title": r["title"],
            "labels": r["labels"],
            "createdAt": r["created_at"],
            "assignees": r.get("assignees") or [],
        }
        for r in gh_pages("issues?state=open&per_page=100")
        if "pull_request" not in r
    ]
    for r in rows:
        r["names"] = {lab["name"] for lab in r["labels"]}
    return rows


# A cursor names a row, so a PR that closes while later pages are read moves no
# other row. REST pages by row count, and that shift drops one open PR silently.
OPEN_PRS_QUERY = """
query($owner: String!, $name: String!, $after: String) {
  repository(owner: $owner, name: $name) {
    pullRequests(states: OPEN, first: 100, after: $after) {
      pageInfo { hasNextPage endCursor }
      nodes {
        number title isDraft createdAt body headRefOid headRefName baseRefName
        labels(first: 100) { nodes { name } }
      }
    }
  }
}"""


def open_prs() -> list[dict]:
    owner, name = repo().split("/", 1)
    nodes: list[dict] = []
    after = None
    while True:
        args = ["api", "graphql", "-f", f"query={OPEN_PRS_QUERY}", "-f", f"owner={owner}", "-f", f"name={name}"]
        if after:
            args += ["-f", f"after={after}"]
        data = gh_json(*args)
        if not isinstance(data, dict) or data.get("errors"):
            raise Instrument(f"open pull requests: {str(data.get('errors') if isinstance(data, dict) else data)[:200]}")
        try:
            conn = data["data"]["repository"]["pullRequests"]
            nodes += conn["nodes"]
            more, after = conn["pageInfo"]["hasNextPage"], conn["pageInfo"]["endCursor"]
        except (KeyError, TypeError) as exc:
            raise Instrument("open pull requests: the answer has no pullRequests page") from exc
        if not more:
            break
        if not after:
            raise Instrument("open pull requests: a next page with no cursor")
    rows = [
        {
            "number": n["number"],
            "title": n["title"],
            "isDraft": n["isDraft"],
            "labels": n["labels"]["nodes"],
            "body": n.get("body"),
            "createdAt": n["createdAt"],
            "headRefOid": n["headRefOid"],
            "headRefName": n["headRefName"],
            "baseRefName": n["baseRefName"],
        }
        for n in nodes
    ]
    for r in rows:
        r["names"] = {lab["name"] for lab in r["labels"]}
        r["lane"] = lane_of(r["names"])
        r["refs"] = refs(r.get("body") or "")
    return rows


def refs(body: str) -> set[int]:
    return {int(n) for group in REFS.findall(body) for n in re.findall(r"#(\d+)", group)}


def lane_labels() -> list[str]:
    # gh prints nothing, not [], when no label matches.
    out = gh("label", "list", "--search", "lane:", "--limit", "100", "--json", "name")
    rows = json.loads(out) if out.strip() else []
    return sorted(r["name"][5:] for r in rows if r["name"].startswith("lane:"))


def lane_of(names: set[str]) -> str:
    lanes = sorted(n[5:] for n in names if n.startswith("lane:"))
    return ",".join(lanes) if lanes else "none"


def priority(names: set[str]) -> str:
    for p in PRIORITIES:
        if p in names:
            return p
    return "none"


def by_priority(rows: list[dict]) -> list[dict]:
    order = {p: i for i, p in enumerate(PRIORITIES)}
    return sorted(rows, key=lambda r: (order.get(priority(r["names"]), 9), r["number"]))


def taken_by(prs: list[dict]) -> dict[int, int]:
    out: dict[int, int] = {}
    for pr in prs:
        for n in pr["refs"]:
            out.setdefault(n, pr["number"])
    return out


# ── board state derived from its tags ────────────────────────────────────────


def director(board_acts: list[dict]) -> dict | None:
    """The newest director-claim not followed by that agent's stand-down."""
    current = None
    for a in board_acts:
        if a["action"] == "director-claim":
            current = a
        elif a["action"] == "stand-down" and current and a["agent"] == current["agent"] and "lane" not in a["fields"]:
            current = None
    return current


def roster(all_acts: list[dict]) -> dict[str, dict]:
    """Newest registration per lane, over the previous board and this one.
    The previous board's roster stands for a lane not yet registered here,
    so a rotation does not unseat live lanes; `here` says which board holds
    the seat. A lane stand-down clears the seat when its own agent posts it,
    or when the director does: the director's is how a dead seat is cleared."""
    lanes: dict[str, dict] = {}
    for a in all_acts:
        lane = a["fields"].get("lane")
        if not lane:
            continue
        if a["action"] == "register":
            lanes[lane] = {"agent": a["agent"], "at": a["at"], "thread": t3_thread(a), "here": not a.get("_prev")}
        elif (
            a["action"] == "stand-down"
            and lane in lanes
            and (lanes[lane]["agent"] == a["agent"] or a["fields"].get("skill") == "pr-director")
        ):
            lanes.pop(lane)
    return lanes


def t3_thread(a: dict) -> str:
    m = T3_LINE.search("\n".join(a["lines"]))
    return m.group(1) if m else "none"


def heartbeat(body: str) -> str | None:
    first = (body or "").splitlines()[:1]
    m = HEARTBEAT.match(first[0]) if first else None
    return m.group(1) if m else None


def board_line(b: dict, board_acts: list[dict]) -> str:
    opened = parse_iso(b["createdAt"])
    rotate = "due" if local_date(opened) != local_date(now()) else "no"
    d = director(board_acts)
    hb = heartbeat(b.get("body", ""))
    hb_m = minutes_since(hb) if hb else None
    stale = int(os.environ.get("AOS_DIRECTOR_STALE_M", "30"))
    live = "yes" if d and hb_m is not None and hb_m <= stale else "no"
    extra = ""
    if len(b.get("_open_boards", [])) > 1:
        extra = "|open_boards=" + ",".join(map(str, b["_open_boards"]))
    return (
        f"BOARD|{b['number']}|opened={local_date(opened)}|rotate={rotate}"
        f"|director={d['agent'] if d else 'none'}|thread={t3_thread(d) if d else 'none'}"
        f"|heartbeat_m={hb_m if hb_m is not None else 'none'}|live={live}{extra}"
    )


def act_lines(kind: str, a: dict, max_lines: int = 20) -> list[str]:
    lane = a["fields"].get("lane", "-")
    out = [f"{kind}|{a['id']}|{a['action']}|lane={lane}|agent={a['agent']}"]
    out.extend(f"  {line}" for line in a["lines"][:max_lines])
    if len(a["lines"]) > max_lines:
        out.append(f"  … {len(a['lines']) - max_lines} more lines: gh api repos/{repo()}/issues/comments/{a['id']}")
    return out


def print_act(kind: str, a: dict, max_lines: int = 20) -> None:
    for line in act_lines(kind, a, max_lines):
        print(line)


def mark(all_acts: list[dict], last_id: int) -> int:
    # Forge comment ids grow across every issue, so one mark covers the old
    # board and the new one: an act posted late to a closed board still reads.
    return max([last_id, *[a["id"] for a in all_acts]])


def plan_lanes(body: str) -> list[str]:
    m = re.search(r"^\*\*Lanes:\*\*(.*)$", plan_of(body), re.M)
    return sorted(set(re.findall(r"([a-z0-9-]+)\s*=", m.group(1)))) if m else []


def read_turn() -> dict | None:
    path = home() / "board" / "merge-turn.json"
    return json.loads(path.read_text()) if path.exists() else None


def read_queue() -> list[dict]:
    """The lanes waiting for the merge turn, oldest first. A request older
    than the stale timeout drops out: its seat stopped asking."""
    path = home() / "board" / "merge-queue.json"
    queue = json.loads(path.read_text()) if path.exists() else []
    stale_m = int(os.environ.get("AOS_MERGE_TURN_M", "120"))
    return [r for r in queue if minutes_since(r["at"]) < stale_m]


def save_queue(queue: list[dict]) -> None:
    write_atomic(home() / "board" / "merge-queue.json", json.dumps(queue))


def queue_lines(queue: list[dict]) -> list[str]:
    if not queue:
        return ["MERGE-QUEUE|none"]
    return [
        f"MERGE-QUEUE|{i}|lane={r['lane']}|agent={r['agent']}|prs={','.join(map(str, r.get('prs', []))) or 'none'}"
        f"|age_m={minutes_since(r['at'])}" + ("|p0=main-red-fix" if r.get("p0") else "")
        for i, r in enumerate(queue, 1)
    ]


def land_path(lane: str) -> Path:
    """The lane's land record (#47): `pr-merge-land.sh --lane` beats it at
    each step and every PR_MERGE_BEAT_S seconds while it runs, and marks it
    `done` on exit. A run the harness killed never marks it done."""
    return home() / "board" / f"land-{lane}.json"


def read_land(lane: str) -> dict | None:
    path = land_path(lane)
    try:
        return json.loads(path.read_text()) if path.exists() else None
    except ValueError:
        return None


def land_state(rec: dict | None) -> str:
    """none: no run since the turn was taken. done: the last run ended.
    live: a run beat in the last AOS_LAND_STALE_M minutes. dead: a run that
    stopped beating and never ended: its process is gone (#47)."""
    if not rec:
        return "none"
    if "done" in rec:
        return "done"
    return "live" if minutes_since(rec["at"]) < int(os.environ.get("AOS_LAND_STALE_M", "3")) else "dead"


def land_line(rec: dict) -> str:
    return (
        f"LAND|lane={rec['lane']}|pr={rec.get('pr') or 'none'}|step={rec.get('step') or 'none'}"
        f"|state={land_state(rec)}|beat_m={minutes_since(rec['at'])}" + (f"|rc={rec['done']}" if "done" in rec else "")
    )


def read_main_red() -> dict | None:
    """The director's main-red mark (#31), or None. Set, it never expires:
    `main_red_line` prints its age so a forgotten mark is easy to see."""
    path = home() / "board" / "main-red.json"
    return json.loads(path.read_text()) if path.exists() else None


def main_red_line(mark: dict) -> str:
    note = " ".join(str(mark.get("note") or "none").replace("|", "/").split())
    # issue= (#61) shows only when the director named the red's issue: a PR that closes it is the fix.
    issue = f"|issue={mark['issue']}" if mark.get("issue") else ""
    return f"MAIN-RED|set|agent={mark['agent']}|age_m={minutes_since(mark['at'])}{issue}|note={note}"


def turn_line(cur: dict | None) -> str:
    if not cur:
        return "MERGE-TURN|free"
    age = minutes_since(cur["at"])
    stale = "yes" if age >= int(os.environ.get("AOS_MERGE_TURN_M", "120")) else "no"
    return (
        f"MERGE-TURN|held|lane={cur['lane']}|agent={cur['agent']}|thread={cur.get('thread') or 'none'}"
        f"|prs={','.join(map(str, cur.get('prs', []))) or 'none'}|age_m={age}|stale={stale}"
    )


def plan_of(body: str) -> str:
    _, sep, rest = (body or "").partition(PLAN_HEAD + "\n")
    return rest.strip() if sep else ""


# ── one state per issue: `aos-project.py status` and `sync` both read it ─────

# `AOS_PROJECT` is `<owner>/<number>` of a GitHub project, or empty (no board).
PROJECT = " ".join(_FACTS.get("AOS_PROJECT", []))
# The board's Status options, in board order (`aos-project.py setup` adds the missing ones).
STATUSES = ("Inbox", "Backlog", "Ready", "In progress", "In review", "Needs you", "Done")
# How a launched seat's thread gets its title: `template` (board.py title, the default) or
# `generate` (that title, then T3 regenerates it once the seat has answered).
THREAD_TITLES = (_FACTS.get("AOS_THREAD_TITLES") or ["template"])[0]
# An issue that waits on the owner: parked, held by the director, or waiting on a design.
NEEDS_YOU = {*_FACTS["AOS_PARKED"], "held", DESIGN}


def _release(standing: dict[str, dict], ever: set[str], agent: str, named: str | None) -> None:
    """`tags.md`, "Claims and holds": a release cancels the poster's own claim,
    or the one `for=` names. From a seat that never claimed, it cancels all."""
    if named:
        standing.pop(named, None)
    elif agent in ever:
        standing.pop(agent, None)
    else:
        standing.clear()


def pr_review(pr_acts: list[dict], head: str | None) -> dict:
    """A PR's review state from its tags: the standing claims and holds, a live
    signoff on this head, the findings no ack names, and the seat that acted last."""
    claims: dict[str, dict] = {}
    holds: dict[str, dict] = {}
    claimed: set[str] = set()
    held: set[str] = set()
    findings: list[int] = []
    acked: set[int] = set()
    signoff: dict | None = None
    last: dict | None = None
    for a in pr_acts:
        action, fields, agent = a["action"], a["fields"], a["agent"]
        if signoff and action != "review-release":
            # Silence after signoff: any later tagged act, a reopen included, voids it here.
            signoff = None
        if action == "review-claim":
            claims[agent] = a
            claimed.add(agent)
        elif action == "review-release":
            _release(claims, claimed, agent, fields.get("for"))
        elif action == "hold":
            holds[agent] = a
            held.add(agent)
        elif action == "hold-clear":
            _release(holds, held, agent, fields.get("for"))
        elif action == "finding":
            findings.append(a["id"])
        elif action == "finding-ack":
            acked |= {int(x) for x in fields.get("ids", "").split(",") if x.strip().isdigit()}
        elif action == "signoff":
            signoff = a
        last = a
    open_findings = [i for i in findings if i not in acked]
    signed = bool(signoff and head and signoff["fields"].get("head") == head)
    if signed:
        review = "signed-off"
    elif holds:
        review = "hold"
    elif open_findings:
        review = f"findings={len(open_findings)}"
    elif claims:
        review = "claimed"
    else:
        review = "unclaimed"
    return {
        "review": review,
        "claims": sorted(claims),
        "holds": sorted(holds),
        "findings": open_findings,
        "signed_off": signed,
        "seat": last["agent"] if last else "none",
        "thread": t3_thread(last) if last else "none",
        "last_at": last["at"] if last else None,
    }


def area_of(names: set[str]) -> str:
    rest = names - NOT_CANDIDATE - NOT_AREA - set(PRIORITIES) - set(KINDS)
    return ",".join(sorted(n for n in rest if not n.startswith("lane:"))) or "none"


def derive_state(issue: dict, pr: dict | None = None, lane_threads: dict[str, str] | None = None) -> dict:
    """The one board state of an issue. `issue` has `number`, `state`, `names`
    (its labels) and optionally `milestone`; `pr` is its linked open PR (from
    `open_prs()`, plus `acts`, its tagged comments), or None. `lane_threads`
    maps a lane to its coordinator's T3 thread (the active board's roster).

    The status, first rule that holds: Done (closed) · Needs you (a NEEDS_YOU
    label) · In review (a ready PR) · In progress (a draft PR) · Ready (the
    `ready` label) · Backlog (a priority label) · Inbox (untriaged). The active
    board's own issue is not work: its status is None."""
    names = set(issue["names"])
    pri = priority(names)
    lane = pr["lane"] if pr and pr.get("lane", "none") != "none" else lane_of(names)
    rev = pr_review(pr.get("acts", []), pr.get("headRefOid")) if pr else None
    if LABEL in names:
        status = None
    elif str(issue.get("state", "OPEN")).upper() == "CLOSED":
        status = "Done"
    elif names & NEEDS_YOU:
        status = "Needs you"
    elif pr:
        status = "In progress" if pr["isDraft"] else "In review"
    elif "ready" in names:
        status = "Ready"
    elif pri != "none":
        status = "Backlog"
    else:
        status = "Inbox"
    thread = rev["thread"] if rev else "none"
    if thread == "none" and lane != "none":
        thread = (lane_threads or {}).get(lane.split(",")[0], "none")
    return {
        "number": issue["number"],
        "status": status,
        "priority": pri,
        "lane": lane,
        "area": area_of(names),
        "milestone": issue.get("milestone") or "none",
        "pr": pr["number"] if pr else None,
        "draft": bool(pr and pr["isDraft"]),
        "review": rev["review"] if rev else "none",
        "seat": rev["seat"] if rev else "none",
        "thread": thread,
        "needs": sorted(names & NEEDS_YOU),
    }
