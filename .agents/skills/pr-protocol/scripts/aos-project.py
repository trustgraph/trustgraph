#!/usr/bin/env -S uv run --script
"""aos-project.py — the fleet's status snapshot, and the view-only project board.

    aos-project.py status [--release [<milestone>]] [--issue <n>] [--lane <x>] [--json] [--fresh]
    aos-project.py setup     add the board's missing fields and options; print the views to add by hand
    aos-project.py sync      write each issue's state to the board, only the fields that changed

`status` needs no board. It reads the forge in one GraphQL call and keeps the
answer in `<primary checkout>/.aos/status.json` for AOS_STATUS_MAX_AGE_S
seconds (120), so a second question costs no call. `--fresh` reads again.
`sync` always reads fresh, and leaves its read in the same cache.

The board is the project `AOS_PROJECT` names in .aos-pr-skills.env
(`<owner>/<number>`; empty = no board, and `sync` does nothing). Data flows one
way: forge → board. Neither command writes to an issue or a PR.

One state per issue (board_core.derive_state), so `status` and the board never
disagree: Inbox · Backlog · Ready · In progress · In review · Needs you · Done.

`status` lines (each section in a fixed order; empty sections print nothing):

    STATUS|repo=<o/r>|at=<iso>|age_s=<s>|board=<o/n|none>|issues=<n>|prs=<n>
    RELEASE|<milestone>|due=<date|none>|done=<closed>/<total>        or RELEASE|none
    COUNT|Inbox=<n>|Backlog=<n>|…|Needs you=<n>
    FLIGHT|<issue|none>|<priority>|pr=<n>|draft|ready|lane=<x>|seat=<signature>|thread=<id>|<status>|review=<r>|age=<a>|<title>
    NEEDS|<issue>|<priority>|<labels>|<title>
    QUEUE|<lane>|<n>|#<a>,#<b>,…                                         ready, no PR yet, by priority
    BLOCKED|<issue|pr=n>|by=<what>|<title>                               an open blocking issue, a hold, open findings
    MERGED|<pr>|issues=<#a,…|none>|ago=<a>|<title>                       the last 24 hours
    INBOX|<issue>|<title>                                                untriaged (at most 10, then INBOX|+<n>)

`--issue <n>` prints one ISSUE line; `--release` an ITEM line per open issue
in the milestone; `--lane` keeps only that lane's lines.

Exit 0 is an answer; exit 2 is INSTRUMENT (a read failed or came back full);
exit 1 is a refusal (no AOS_PROJECT for `setup`).

Env: GH_REPO; AOS_STATUS_MAX_AGE_S (120); AOS_BOARD_HOME, AOS_BOARD_NOW (tests).
"""

from __future__ import annotations

import argparse
import contextlib
import fcntl
import json
import os
import re
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from board_core import (  # noqa: E402 — after the path insert: -I and -P drop the script directory
    LABEL,
    PRIORITIES,
    PROJECT,
    STATUSES,
    Instrument,
    acts,
    derive_state,
    gh,
    home,
    iso,
    lane_of,
    minutes_since,
    now,
    parse_iso,
    pr_review,
    refs,
    roster,
    run,
)

MAX_AGE_S = int(os.environ.get("AOS_STATUS_MAX_AGE_S", "120"))
INBOX_SHOWN = 10
NEEDS_SHOWN = 15
MERGED_SHOWN = 12
TITLE = 70
MERGED_H = 24
BATCH = 20

FORGE = (
    """
query AosForge($owner: String!, $name: String!) {
  repository(owner: $owner, name: $name) {
    issues(states: OPEN, first: 100, orderBy: {field: CREATED_AT, direction: ASC}) { ...Issues }
    pullRequests(states: OPEN, first: 100, orderBy: {field: CREATED_AT, direction: DESC}) { ...Prs }
    merged: pullRequests(states: MERGED, last: 30, orderBy: {field: UPDATED_AT, direction: ASC}) {
      nodes { number title mergedAt body }
    }
    milestones(states: OPEN, first: 20) {
      nodes { title dueOn open: issues(states: OPEN) { totalCount } closed: issues(states: CLOSED) { totalCount } }
    }
    board: issues(states: OPEN, labels: ["%s"], first: 3) {
      nodes { number comments(last: 100) { nodes { databaseId createdAt body } } }
    }
  }
}
"""
    % LABEL
)

PR_FRAGMENT = """
fragment Prs on PullRequestConnection {
  pageInfo { hasNextPage endCursor }
  nodes {
    number title isDraft createdAt body headRefOid
    labels(first: 30) { nodes { name } }
    comments(last: 100) { nodes { databaseId createdAt body } }
  }
}
"""

PRS = """
query AosPrs($owner: String!, $name: String!, $after: String) {
  repository(owner: $owner, name: $name) {
    pullRequests(states: OPEN, first: 100, after: $after, orderBy: {field: CREATED_AT, direction: DESC}) { ...Prs }
  }
}
"""

ISSUES = """
query AosIssues($owner: String!, $name: String!, $after: String) {
  repository(owner: $owner, name: $name) {
    issues(states: OPEN, first: 100, after: $after, orderBy: {field: CREATED_AT, direction: ASC}) { ...Issues }
  }
}
"""

ISSUE_FRAGMENT = """
fragment Issues on IssueConnection {
  totalCount
  pageInfo { hasNextPage endCursor }
  nodes {
    id number title createdAt
    labels(first: 30) { nodes { name } }
    milestone { title }
    blockedBy(first: 10) { nodes { number state } }
  }
}
"""

SELECT_VALUE = "... on ProjectV2ItemFieldSingleSelectValue { name optionId }"
BOARD = """
query AosBoard($owner: String!, $number: Int!, $after: String) {
  repositoryOwner(login: $owner) {
    ... on ProjectV2Owner {
      projectV2(number: $number) {
        id title viewerCanUpdate
        fields(first: 50) {
          nodes {
            ... on ProjectV2FieldCommon { id name dataType }
            ... on ProjectV2SingleSelectField { options { id name color description } }
          }
        }
        items(first: 100, after: $after) {
          pageInfo { hasNextPage endCursor }
          nodes {
            id isArchived
            content { __typename ... on Issue { number state repository { nameWithOwner } labels(first: 30) { nodes { name } } } }
            status: fieldValueByName(name: "Status") { %s }
            priority: fieldValueByName(name: "Priority") { %s }
            lane: fieldValueByName(name: "Lane") { %s }
            seat: fieldValueByName(name: "Seat") { ... on ProjectV2ItemFieldTextValue { text } }
          }
        }
      }
    }
  }
}
""" % (SELECT_VALUE, SELECT_VALUE, SELECT_VALUE)

# The views and workflows GitHub's API cannot make or switch: `setup` prints them.
VIEWS = (
    ("Needs you", 'table, filter status:"Needs you"'),
    ("By lane", "board, column by Status, group by Lane"),
)
WORKFLOWS = (
    ("on", "Auto-add to project: is:issue is:open, this repo"),
    ("on", "Auto-add sub-issues to project"),
    ("on", "Item added to project: Status Backlog (sync corrects it)"),
    ("on", "Item closed: Status Done"),
    ("on", "Pull request merged: Status Done"),
    ("on", "Auto-archive items: is:closed updated:<@today-14d (keeps the items sync reads few)"),
    ("off", "Auto-close issue (the board never writes to an issue)"),
    ("off", "Pull request linked to issue (sync owns In progress and In review)"),
)
NEW_STATUS = {
    "Inbox": ("GRAY", "Untriaged: no priority label yet"),
    "Needs you": ("RED", "Waits on the owner: parked, held or design-wanted"),
}
COLORS = ("BLUE", "GREEN", "YELLOW", "ORANGE", "PINK", "PURPLE", "GRAY", "RED")


# ── reads ────────────────────────────────────────────────────────────────────


def graphql(query: str, **variables) -> dict:
    body = json.dumps({"query": query, "variables": variables})
    out = run(["gh", "api", "graphql", "--input", "-"], stdin=body)
    try:
        data = json.loads(out)
    except json.JSONDecodeError as exc:
        raise Instrument("gh api graphql returned no JSON") from exc
    if data.get("errors"):
        raise Instrument("graphql: " + "; ".join(e.get("message", "?") for e in data["errors"])[:300])
    return data["data"]


def repo_name() -> str:
    """GH_REPO, else the origin remote's GitHub path (no call), else `gh repo view`."""
    if named := os.environ.get("GH_REPO"):
        return named
    try:
        url = run(["git", "remote", "get-url", "origin"]).strip()
    except Instrument:
        url = ""
    m = re.search(r"github\.com(?::\d+)?[:/]([^/\s]+)/([^/\s]+?)(?:\.git)?/?$", url)
    if m:
        return f"{m.group(1)}/{m.group(2)}"
    return gh("repo", "view", "--json", "nameWithOwner", "--jq", ".nameWithOwner").strip()


def _names(node: dict) -> list[str]:
    return sorted(lab["name"] for lab in (node.get("labels") or {}).get("nodes", []))


def _comments(node: dict) -> list[dict]:
    return [
        {"id": c["databaseId"], "created_at": c["createdAt"], "body": c["body"] or ""}
        for c in (node.get("comments") or {}).get("nodes", [])
        if c.get("databaseId") is not None
    ]


def read_forge(repo: str) -> dict:
    """The snapshot: open issues, open PRs with their comments, the last
    merges, open milestones and the active board's acts."""
    owner, name = repo.split("/", 1)
    data = graphql(FORGE + ISSUE_FRAGMENT + PR_FRAGMENT, owner=owner, name=name)["repository"]
    conn = data["issues"]
    issue_nodes = list(conn["nodes"])
    while conn["pageInfo"]["hasNextPage"]:
        conn = graphql(ISSUES + ISSUE_FRAGMENT, owner=owner, name=name, after=conn["pageInfo"]["endCursor"])[
            "repository"
        ]["issues"]
        issue_nodes += conn["nodes"]
    pr_conn = data["pullRequests"]
    pr_nodes = list(pr_conn["nodes"])
    while pr_conn["pageInfo"]["hasNextPage"]:
        pr_conn = graphql(PRS + PR_FRAGMENT, owner=owner, name=name, after=pr_conn["pageInfo"]["endCursor"])[
            "repository"
        ]["pullRequests"]
        pr_nodes += pr_conn["nodes"]
    issues = [
        {
            "id": n["id"],
            "number": n["number"],
            "title": n["title"],
            "createdAt": n["createdAt"],
            "labels": _names(n),
            "milestone": (n.get("milestone") or {}).get("title"),
            "blockedBy": [b["number"] for b in (n.get("blockedBy") or {}).get("nodes", []) if b["state"] == "OPEN"],
        }
        for n in issue_nodes
    ]
    prs = [
        {
            "number": n["number"],
            "title": n["title"],
            "isDraft": n["isDraft"],
            "createdAt": n["createdAt"],
            "body": n.get("body") or "",
            "headRefOid": n.get("headRefOid"),
            "labels": _names(n),
            "comments": _comments(n),
        }
        for n in pr_nodes
    ]
    merged = [
        {
            "number": n["number"],
            "title": n["title"],
            "mergedAt": n["mergedAt"],
            "refs": sorted(refs(n.get("body") or "")),
        }
        for n in data["merged"]["nodes"]
        if n.get("mergedAt")
    ]
    milestones = [
        {
            "title": n["title"],
            "dueOn": n.get("dueOn"),
            "open": n["open"]["totalCount"],
            "closed": n["closed"]["totalCount"],
        }
        for n in data["milestones"]["nodes"]
    ]
    boards = data["board"]["nodes"]
    board = {"number": boards[0]["number"], "comments": _comments(boards[0])} if boards else None
    return {
        "at": iso(now()),
        "repo": repo,
        "issues": issues,
        "prs": prs,
        "merged": merged,
        "milestones": milestones,
        "board": board,
    }


def cache_path() -> Path:
    return home() / "status.json"


def save_cache(snap: dict) -> None:
    p = cache_path()
    tmp = p.with_suffix(f".{os.getpid()}.tmp")  # its own name: status and the watch's sync can write at once
    tmp.write_text(json.dumps(snap))
    tmp.replace(p)


def snapshot(fresh: bool = False) -> tuple[dict, int]:
    """The cached snapshot when it is young enough, else a new read. Returns it and its age in seconds."""
    repo = repo_name()
    if not fresh:
        try:
            snap = json.loads(cache_path().read_text())
            age = int((now() - parse_iso(snap["at"])).total_seconds())
            if snap.get("repo") == repo and 0 <= age <= MAX_AGE_S:
                return snap, age
        except (OSError, ValueError, KeyError):
            pass
    snap = read_forge(repo)
    save_cache(snap)
    return snap, 0


# ── the model: one row per open issue, one per open PR ──────────────────────


def model(snap: dict) -> dict:
    """Every open issue's derived state, the PRs, the releases: what both
    `status` and `sync` read."""
    prs = []
    for p in snap["prs"]:
        names = set(p["labels"])
        prs.append({**p, "names": names, "lane": lane_of(names), "refs": refs(p["body"]), "acts": acts(p["comments"])})
    linked: dict[int, dict] = {}
    for p in prs:  # newest first, like board_core.taken_by
        for n in p["refs"]:
            linked.setdefault(n, p)
    lane_threads: dict[str, str] = {}
    if snap.get("board"):
        lane_threads = {lane: seat["thread"] for lane, seat in roster(acts(snap["board"]["comments"])).items()}
    rows = []
    for i in snap["issues"]:
        names = set(i["labels"])
        st = derive_state(
            {"number": i["number"], "state": "OPEN", "names": names, "milestone": i.get("milestone")},
            linked.get(i["number"]),
            lane_threads,
        )
        st.update(title=i["title"], createdAt=i["createdAt"], blockedBy=i.get("blockedBy", []), id=i.get("id"))
        rows.append(st)
    return {"rows": rows, "prs": prs, "linked": linked, "lane_threads": lane_threads}


def current_release(milestones: list[dict]) -> dict | None:
    """The open milestone due first; with no due dates, the one with the most open issues."""
    if not milestones:
        return None
    due = [m for m in milestones if m.get("dueOn")]
    if due:
        return min(due, key=lambda m: m["dueOn"])
    return max(milestones, key=lambda m: (m["open"], m["title"]))


def short(title: str) -> str:
    """A title cut to TITLE characters: the snapshot stays near 1-2k tokens."""
    return title if len(title) <= TITLE else title[: TITLE - 1] + "…"


def capped(kind: str, lines: list[str], limit: int) -> list[str]:
    return lines[:limit] + ([f"{kind}|+{len(lines) - limit}"] if len(lines) > limit else [])


def ago(at: str) -> str:
    m = max(0, minutes_since(at))
    if m < 60:
        return f"{m}m"
    if m < 48 * 60:
        return f"{m // 60}h"
    return f"{m // 1440}d"


def _pri_key(row: dict) -> tuple:
    order = {p: k for k, p in enumerate(PRIORITIES)}
    return (order.get(row["priority"], 9), row["number"])


def release_line(m: dict | None) -> str:
    if not m:
        return "RELEASE|none"
    due = (m.get("dueOn") or "none")[:10]
    return f"RELEASE|{m['title']}|due={due}|done={m['closed']}/{m['open'] + m['closed']}"


def flight_lines(mod: dict, lane: str | None) -> list[str]:
    by_pr = {}
    for r in mod["rows"]:
        if r["pr"] is not None:
            by_pr.setdefault(r["pr"], []).append(r)
    out = []
    for p in sorted(mod["prs"], key=lambda p: p["number"]):
        rows = by_pr.get(p["number"]) or [None]
        for r in rows:
            plane = r["lane"] if r else p["lane"]
            if lane and lane not in plane.split(","):
                continue
            if r:
                seat, thread, status, review = r["seat"], r["thread"], r["status"], r["review"]
                head = f"FLIGHT|{r['number']}|{r['priority']}"
                title = r["title"]
            else:
                # A PR that links no open issue: the same derive_state, on the PR's own labels.
                st = derive_state({"number": None, "state": "OPEN", "names": p["names"]}, p, mod["lane_threads"])
                seat, thread, status, review = st["seat"], st["thread"], st["status"], st["review"]
                head = f"FLIGHT|none|{st['priority']}"
                title = p["title"]
            state = "draft" if p["isDraft"] else "ready"
            out.append(
                f"{head}|pr={p['number']}|{state}|lane={plane}|seat={seat}|thread={thread}|{status}"
                f"|review={review}|age={ago(p['createdAt'])}|{short(title)}"
            )
    return out


def blocked_lines(mod: dict, lane: str | None) -> list[str]:
    out = []
    for r in sorted(mod["rows"], key=_pri_key):
        if lane and lane not in r["lane"].split(","):
            continue
        if r["blockedBy"]:
            out.append(f"BLOCKED|{r['number']}|by={','.join('#' + str(n) for n in r['blockedBy'])}|{short(r['title'])}")
    for p in sorted(mod["prs"], key=lambda p: p["number"]):
        if lane and lane not in p["lane"].split(","):
            continue
        rev = pr_review(p["acts"], p.get("headRefOid"))
        why = []
        if rev["holds"]:
            why.append("hold:" + ",".join(rev["holds"]))
        if rev["findings"]:
            why.append("findings:" + ",".join(map(str, rev["findings"])))
        if why:
            out.append(f"BLOCKED|pr={p['number']}|by={';'.join(why)}|{short(p['title'])}")
    return out


def status_lines(snap: dict, age: int, args) -> list[str]:
    mod = model(snap)
    rows, lane = mod["rows"], args.lane
    out = [
        f"STATUS|repo={snap['repo']}|at={snap['at']}|age_s={age}|board={PROJECT or 'none'}"
        f"|issues={len(rows)}|prs={len(mod['prs'])}"
    ]
    if args.issue is not None:
        return out + issue_lines(rows, args.issue)
    if args.release is not None:
        ms = snap["milestones"]
        m = next((x for x in ms if x["title"] == args.release), None) if args.release else current_release(ms)
        if args.release and not m:
            return out + [f"RELEASE|{args.release}|not an open milestone"]
        out.append(release_line(m))
        if m:
            for r in sorted((r for r in rows if r["milestone"] == m["title"]), key=_pri_key):
                if lane and lane not in r["lane"].split(","):
                    continue
                pr = f"pr={r['pr']}" if r["pr"] else "pr=none"
                out.append(
                    f"ITEM|{r['number']}|{r['status']}|{r['priority']}|lane={r['lane']}|{pr}|{short(r['title'])}"
                )
        return out
    out.append(release_line(current_release(snap["milestones"])))
    scoped = [r for r in rows if not lane or lane in r["lane"].split(",")]
    counts = {s: 0 for s in STATUSES if s != "Done"}
    for r in scoped:
        if r["status"] in counts:
            counts[r["status"]] += 1
    out.append("COUNT|" + "|".join(f"{k}={v}" for k, v in counts.items()))
    out += flight_lines(mod, lane)
    needs = sorted((r for r in scoped if r["status"] == "Needs you"), key=_pri_key)
    out += capped(
        "NEEDS",
        [f"NEEDS|{r['number']}|{r['priority']}|{','.join(r['needs'])}|{short(r['title'])}" for r in needs],
        NEEDS_SHOWN,
    )
    queues: dict[str, list[dict]] = {}
    for r in scoped:
        if r["status"] == "Ready":
            for ln in r["lane"].split(","):
                queues.setdefault(ln, []).append(r)
    for ln in sorted(queues):
        if lane and ln != lane:
            continue
        q = sorted(queues[ln], key=_pri_key)
        out.append(f"QUEUE|{ln}|{len(q)}|" + ",".join(f"#{r['number']}" for r in q))
    out += blocked_lines(mod, lane)
    if not lane:
        merged = [
            f"MERGED|{m['number']}|issues={','.join(f'#{n}' for n in m['refs']) or 'none'}|ago={ago(m['mergedAt'])}"
            f"|{short(m['title'])}"
            for m in sorted(snap["merged"], key=lambda m: m["mergedAt"], reverse=True)
            if minutes_since(m["mergedAt"]) <= MERGED_H * 60
        ]
        out += capped("MERGED", merged, MERGED_SHOWN)
    inbox = sorted((r for r in scoped if r["status"] == "Inbox"), key=lambda r: r["number"])
    out += capped("INBOX", [f"INBOX|{r['number']}|{short(r['title'])}" for r in inbox], INBOX_SHOWN)
    return out


def issue_lines(rows: list[dict], n: int) -> list[str]:
    r = next((r for r in rows if r["number"] == n), None)
    if r is None:
        # Not open, so not in the snapshot: one read for it.
        data = json.loads(gh("issue", "view", str(n), "--json", "number,state,title,labels,milestone"))
        names = {lab["name"] for lab in data.get("labels", [])}
        r = derive_state(
            {
                "number": n,
                "state": data["state"],
                "names": names,
                "milestone": (data.get("milestone") or {}).get("title"),
            }
        )
        r.update(title=data["title"], blockedBy=[])
    blocked = ",".join(f"#{b}" for b in r["blockedBy"]) or "none"
    pr = r["pr"] if r["pr"] is not None else "none"
    return [
        f"ISSUE|{n}|{r['status']}|{r['priority']}|lane={r['lane']}|area={r['area']}|milestone={r['milestone']}"
        f"|pr={pr}|review={r['review']}|seat={r['seat']}|thread={r['thread']}|blocked_by={blocked}|{r['title']}"
    ]


def cmd_status(args) -> int:
    snap, age = snapshot(args.fresh)
    if args.json:
        mod = model(snap)
        out = {
            "repo": snap["repo"],
            "at": snap["at"],
            "age_s": age,
            "board": PROJECT or None,
            "release": current_release(snap["milestones"]),
            "milestones": snap["milestones"],
            "issues": [{k: v for k, v in r.items() if k != "id"} for r in mod["rows"]],
            "prs": [
                {
                    "number": p["number"],
                    "title": p["title"],
                    "isDraft": p["isDraft"],
                    "lane": p["lane"],
                    "refs": sorted(p["refs"]),
                    "createdAt": p["createdAt"],
                }
                for p in mod["prs"]
            ],
            "merged": snap["merged"],
        }
        print(json.dumps(out, indent=1, sort_keys=True))
        return 0
    for line in status_lines(snap, age, args):
        print(line)
    return 0


# ── the board ────────────────────────────────────────────────────────────────


def project_ref() -> tuple[str, int]:
    m = re.fullmatch(r"([A-Za-z0-9-]+)/(\d+)", PROJECT)
    if not m:
        raise Instrument(f"AOS_PROJECT must be <owner>/<number>, not {PROJECT!r}")
    return m.group(1), int(m.group(2))


def read_board() -> dict:
    owner, number = project_ref()
    after = None
    items: list[dict] = []
    while True:
        data = graphql(BOARD, owner=owner, number=number, after=after)
        proj = (data.get("repositoryOwner") or {}).get("projectV2")
        if not proj:
            raise Instrument(f"project {PROJECT} not found, or this gh login cannot read it")
        conn = proj["items"]
        items += conn["nodes"]
        if not conn["pageInfo"]["hasNextPage"]:
            break
        after = conn["pageInfo"]["endCursor"]
    fields = {}
    for f in proj["fields"]["nodes"]:
        if f.get("name"):
            fields[f["name"].lower()] = f
    return {
        "id": proj["id"],
        "title": proj["title"],
        "canUpdate": proj["viewerCanUpdate"],
        "fields": fields,
        "items": items,
    }


def gql_str(s: str) -> str:
    return json.dumps(s)


def option_input(o: dict) -> str:
    parts = [
        f"name: {gql_str(o['name'])}",
        f"color: {o.get('color') or 'GRAY'}",
        f"description: {gql_str(o.get('description') or '')}",
    ]
    if o.get("id"):
        parts.insert(0, f"id: {gql_str(o['id'])}")
    return "{" + ", ".join(parts) + "}"


def update_options(field: dict, options: list[dict]) -> list[dict]:
    """Rewrite a single-select field's options. Every kept option carries its
    id, which GitHub documents as keeping the option and its item values."""
    q = (
        "mutation AosOptions { updateProjectV2Field(input: {fieldId: %s, singleSelectOptions: [%s]}) "
        "{ projectV2Field { ... on ProjectV2SingleSelectField { id options { id name color description } } } } }"
        % (gql_str(field["id"]), ", ".join(option_input(o) for o in options))
    )
    return graphql(q)["updateProjectV2Field"]["projectV2Field"]["options"]


def create_field(project_id: str, name: str, data_type: str, options: list[dict] | None = None) -> dict:
    opts = f", singleSelectOptions: [{', '.join(option_input(o) for o in options)}]" if options else ""
    q = (
        "mutation AosField { createProjectV2Field(input: {projectId: %s, dataType: %s, name: %s%s}) "
        "{ projectV2Field { ... on ProjectV2FieldCommon { id name dataType } "
        "... on ProjectV2SingleSelectField { options { id name color description } } } } }"
        % (gql_str(project_id), data_type, gql_str(name), opts)
    )
    return graphql(q)["createProjectV2Field"]["projectV2Field"]


def merged_options(existing: list[dict], wanted: list[str], new: dict[str, tuple[str, str]]) -> list[dict]:
    """`wanted` in its order, then each option the owner added, right after the
    option it followed. Names match without case, so a template's names are reused."""
    have = {o["name"].lower(): o for o in existing}
    wanted_l = {w.lower() for w in wanted}
    anchored: dict[str | None, list[dict]] = {}
    prev = None
    for o in existing:
        if o["name"].lower() in wanted_l:
            prev = o["name"].lower()
        else:
            anchored.setdefault(prev, []).append(o)
    out = list(anchored.get(None, []))
    for w in wanted:
        color, desc = new.get(w, ("GRAY", ""))
        out.append(have.get(w.lower()) or {"name": w, "color": color, "description": desc})
        out += anchored.get(w.lower(), [])
    return out


def missing(existing: list[dict], wanted: list[str]) -> list[str]:
    have = {o["name"].lower() for o in existing}
    return [w for w in wanted if w.lower() not in have]


def ensure_select(board: dict, name: str, wanted: list[str], new: dict[str, tuple[str, str]], out: list[str]) -> int:
    field = board["fields"].get(name.lower())
    if field is None:
        options = [
            {"name": w, "color": new.get(w, ("GRAY", ""))[0], "description": new.get(w, ("GRAY", ""))[1]}
            for w in wanted
        ]
        create_field(board["id"], name, "SINGLE_SELECT", options)
        out.append(f"CREATE|{name}|single_select|{','.join(wanted)}")
        return 1
    if field.get("dataType") != "SINGLE_SELECT":
        out.append(
            f"CONFLICT|{name}|is {field.get('dataType')}, wants SINGLE_SELECT: rename it on the board, "
            "then run setup again"
        )
        return 0
    absent = missing(field["options"], wanted)
    extra = [o["name"] for o in field["options"] if o["name"].lower() not in {w.lower() for w in wanted}]
    if extra:
        out.append(f"KEEP|{name}|{','.join(extra)}")
    if not absent:
        out.append(f"OK|{name}")
        return 0
    before = {o["id"]: o["name"] for o in field["options"]}
    after = update_options(field, merged_options(field["options"], wanted, new))
    out.append(f"ADD|{name}|{','.join(absent)}")
    kept = {o["id"] for o in after}
    lost = [nm for oid, nm in before.items() if oid not in kept]
    if lost:
        out.append(
            f"WARN|{name}|option ids changed for {','.join(lost)}: their item values are cleared; "
            "run aos-project.py sync to restore every item"
        )
    return 1


def cmd_setup(_args) -> int:
    if not PROJECT:
        print("SETUP|refused|AOS_PROJECT is empty: name the board as <owner>/<number> first")
        return 1
    board = read_board()
    out = [f"SETUP|project={PROJECT}|title={board['title']}|can_update={'yes' if board['canUpdate'] else 'no'}"]
    if not board["canUpdate"]:
        print(out[0])
        print("SETUP|refused|this gh login cannot change the project (it needs Admin or Write, and the project scope)")
        return 1
    changes = ensure_select(board, "Status", list(STATUSES), NEW_STATUS, out)
    changes += ensure_select(board, "Priority", list(PRIORITIES), {}, out)
    lanes = lane_names()
    lane_new = {ln: (COLORS[k % len(COLORS)], f"lane:{ln}") for k, ln in enumerate(lanes)}
    changes += ensure_select(board, "Lane", lanes or ["none"], lane_new, out)
    seat = board["fields"].get("seat")
    if seat is None:
        create_field(board["id"], "Seat", "TEXT")
        out.append("CREATE|Seat|text")
        changes += 1
    elif seat.get("dataType") != "TEXT":
        out.append(f"CONFLICT|Seat|is {seat.get('dataType')}, wants TEXT: rename it on the board, then run setup again")
    else:
        out.append("OK|Seat")
    out += [f"VIEW|{name}|{how}" for name, how in VIEWS]
    out += [f"WORKFLOW|{state}|{what}" for state, what in WORKFLOWS]
    out.append(f"SETUP|done|changes={changes}|next=aos-project.py sync")
    for line in out:
        print(line)
    return 0


def lane_names() -> list[str]:
    # gh prints nothing, not [], when no label matches.
    rows = json.loads(gh("label", "list", "--search", "lane:", "--limit", "100", "--json", "name") or "[]")
    return sorted(r["name"][5:] for r in rows if r["name"].startswith("lane:"))


def _value(item: dict, key: str) -> str | None:
    v = item.get(key) or {}
    return v.get("text") if key == "seat" else v.get("name")


def seat_text(row: dict) -> str | None:
    if row["seat"] == "none":
        return None
    return row["seat"] + (f" t3:{row['thread']}" if row["thread"] != "none" else "")


def desired(row: dict, closed: bool) -> dict[str, str | None]:
    """The board values for one item, from its derive_state row. A closed
    issue sets only its status (Done) and seat (none); its other fields stay
    as the last sync left them."""
    if closed:
        return {"status": row["status"], "seat": seat_text(row)}
    lane = row["lane"].split(",")[0]
    return {
        "status": row["status"],
        "priority": row["priority"] if row["priority"] != "none" else None,
        "lane": lane if lane != "none" else None,
        "seat": seat_text(row),
    }


def option_id(field: dict, name: str) -> str | None:
    return next((o["id"] for o in field.get("options", []) if o["name"].lower() == name.lower()), None)


def write_batch(mutations: list[str]) -> dict:
    """Send the writes BATCH to a request, with a pause between requests (the
    GraphQL budget is shared). Returns each write's answer by its alias."""
    answers: dict = {}
    for k in range(0, len(mutations), BATCH):
        if k:
            time.sleep(float(os.environ.get("AOS_SYNC_PAUSE_S", "1")))
        chunk = mutations[k : k + BATCH]
        answers.update(graphql("mutation AosSync { " + " ".join(f"w{k + j}: {m}" for j, m in enumerate(chunk)) + " }"))
    return answers


def set_value(project: str, item: str, field: dict, value: str | None) -> str:
    ids = f"projectId: {gql_str(project)}, itemId: {gql_str(item)}, fieldId: {gql_str(field['id'])}"
    if value is None:
        return f"clearProjectV2ItemFieldValue(input: {{{ids}}}) {{ clientMutationId }}"
    if field.get("dataType") == "TEXT":
        v = f"text: {gql_str(value)}"
    else:
        v = f"singleSelectOptionId: {gql_str(option_id(field, value) or '')}"
    return f"updateProjectV2ItemFieldValue(input: {{{ids}, value: {{{v}}}}}) {{ clientMutationId }}"


def _same(have: str | None, want: str | None) -> bool:
    return (have or "").lower() == (want or "").lower()


def sync_fields(board: dict) -> dict[str, dict]:
    """The four fields sync writes, or INSTRUMENT naming what setup must add."""
    want = {"status": "SINGLE_SELECT", "priority": "SINGLE_SELECT", "lane": "SINGLE_SELECT", "seat": "TEXT"}
    fields, gaps = {}, []
    for key, kind in want.items():
        f = board["fields"].get(key)
        if f is None or f.get("dataType") != kind:
            gaps.append(key.title())
        else:
            fields[key] = f
    if not gaps:
        gaps = [f"Status:{n}" for n in missing(fields["status"]["options"], list(STATUSES))]
    if gaps:
        raise Instrument(f"the board lacks {','.join(gaps)}: run aos-project.py setup")
    return fields


@contextlib.contextmanager
def sync_lock():
    with open(home() / "board" / "project-sync.lock", "w") as f:
        try:
            fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError:
            yield False
            return
        try:
            yield True
        finally:
            fcntl.flock(f, fcntl.LOCK_UN)


def cmd_sync(_args) -> int:
    if not PROJECT:
        print("SYNC|off|AOS_PROJECT is empty")
        return 0
    with sync_lock() as mine:
        if not mine:
            print("SYNC|busy|another sync runs")
            return 0
        return _sync()


def _sync() -> int:
    board = read_board()
    if not board["canUpdate"]:
        raise Instrument(f"this gh login cannot change {PROJECT}")
    fields = sync_fields(board)
    snap = read_forge(repo_name())
    save_cache(snap)
    rows = {r["number"]: r for r in model(snap)["rows"]}
    repo = snap["repo"].lower()
    items: dict[int, dict] = {}
    for it in board["items"]:
        c = it.get("content") or {}
        if c.get("__typename") == "Issue" and (c.get("repository") or {}).get("nameWithOwner", "").lower() == repo:
            items[c["number"]] = it

    # Open issues the board lacks (an issue opened before the auto-add workflow, say).
    add = sorted(n for n, r in rows.items() if n not in items and r["status"] is not None and r.get("id"))
    wants: dict[int, dict] = {n: desired(rows[n], False) for n in add}
    for n, it in items.items():
        if it.get("isArchived"):
            continue
        content = it.get("content") or {}
        if content.get("state") == "CLOSED":
            names = {lab["name"] for lab in (content.get("labels") or {}).get("nodes", [])}
            wants[n] = desired(derive_state({"number": n, "state": "CLOSED", "names": names}), True)
        elif n in rows:
            wants[n] = desired(rows[n], False)
        # else: opened since the forge read, and the next sync has it.

    # Every refusal comes before the first write.
    absent = sorted(
        {
            w["priority"]
            for w in wants.values()
            if w.get("priority") and not option_id(fields["priority"], w["priority"])
        }
    )
    if absent:
        raise Instrument(f"the board's Priority lacks {','.join(absent)}: run aos-project.py setup")
    if add:
        answers = write_batch(
            [
                f"addProjectV2ItemById(input: {{projectId: {gql_str(board['id'])}, "
                f"contentId: {gql_str(rows[n]['id'])}}}) {{ item {{ id }} }}"
                for n in add
            ]
        )
        for k, n in enumerate(add):
            items[n] = {"id": answers[f"w{k}"]["item"]["id"], "content": {"number": n, "state": "OPEN"}}

    lane_opts = fields["lane"]["options"]
    new_lanes = sorted(
        {w["lane"] for w in wants.values() if w.get("lane") and not option_id(fields["lane"], w["lane"])}
    )
    if new_lanes:
        grown = lane_opts + [
            {"name": ln, "color": COLORS[(len(lane_opts) + k) % len(COLORS)], "description": f"lane:{ln}"}
            for k, ln in enumerate(new_lanes)
        ]
        fields["lane"] = {**fields["lane"], "options": update_options(fields["lane"], grown)}

    mutations, lines = [], []
    for n in sorted(wants):
        it = items[n]
        for key, want in wants[n].items():
            have = _value(it, key)
            if _same(have, want):
                continue
            mutations.append(set_value(board["id"], it["id"], fields[key], want))
            lines.append(f"WRITE|{n}|{fields[key]['name']}|{have or 'none'}->{want or 'none'}")
    if mutations:
        write_batch(mutations)
    for line in lines:
        print(line)
    print(
        f"SYNC|project={PROJECT}|items={len(items)}|added={len(add)}|writes={len(mutations)}"
        f"|lane_options={len(new_lanes)}"
    )
    return 0


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(prog="aos-project.py", description=__doc__.split("\n\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    s = sub.add_parser("status", help="the snapshot: in flight, queued, needs you (no board needed)")
    s.add_argument(
        "--release",
        nargs="?",
        const="",
        default=None,
        metavar="MILESTONE",
        help="the items of a milestone (default: the current one)",
    )
    s.add_argument("--issue", type=int, help="one issue's state")
    s.add_argument("--lane", help="only this lane's lines")
    s.add_argument("--json", action="store_true", help="the whole model as JSON")
    s.add_argument("--fresh", action="store_true", help="read the forge even when the cache is young")
    sub.add_parser("setup", help="add the board's missing fields and options (idempotent)")
    sub.add_parser("sync", help="write each issue's state to the board (only the changes)")
    args = ap.parse_args(argv)
    try:
        return {"status": cmd_status, "setup": cmd_setup, "sync": cmd_sync}[args.cmd](args)
    except Instrument as exc:
        print(f"INSTRUMENT|{exc}")
        return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
