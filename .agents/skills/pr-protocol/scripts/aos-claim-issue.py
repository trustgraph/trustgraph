#!/usr/bin/env -S uv run --script
"""aos-claim-issue.py — claim issues for a PR: open a draft, or link an open PR.

    aos-claim-issue.py <issue>... --branch <name> [--base <branch>] [--title <t>]
                       [--body-file <f>] [--refs] [--lane <x>] [--takeover]
    aos-claim-issue.py <issue>... --pr <n> [--closes] [--takeover]
    env: AOS_AGENT, AOS_SKILL (as aos-tag.sh)

With --branch it pushes one empty commit on the base branch to <name>, or
reuses the empty branch a failed create left. Then it opens a draft PR
against that base, whose body starts with one `Closes #N` line per issue
(`Refs` with --refs). --body-file adds the rest of the body. With --pr it
appends one `Refs #N` line per issue (`Closes` with --closes) to that
PR's body. Either way it then posts an `issue-claim` tag on each issue that
names the PR.

A new draft gets the label `lane:<x>`: from --lane, else from the one lane
label the issues carry. Issues in two lanes and no --lane: no label, and a
NOTE says so.

The base branch is AOS_BASE_BRANCH unless --base names another. A stacked
PR passes --base <the PR below's branch>: the empty commit takes its tree
and parent from origin/<that branch>, the draft opens against it, and the
reuse check asks for a parent on it. Then the draft's diff against the PR
below is empty, with none of the main commits that branch lacks.

One link word per issue, on its own line: the forge links only the first
`#N` after a keyword, so `Closes #1, #2` closes #1 alone.

The PR body is the claim, so the PR is linked before the tag is posted:
`board.py candidates` and `aos-issues.py` read PR bodies only. Closing the
PR, or taking the issue out of its body, releases the claim. No release act
exists. The script does not run check-closing-intent.sh: the forge fills
that field up to a minute late. Run it when you mark the PR ready.

Lines:

    TAKEN|<issue>|pr=<n>|by=<signature>   another open PR links it (exit 3)
    COLLISION|<issue>|pr=<n>              another claim landed at the same time (exit 3)
    CLAIMED|<issue>|pr=<n>|tag=<comment id>
    LINK|<pr url>                         link it to your T3 thread
    T3|rename|<thread>|<title>            new work: run it (t3-thread.py start)
    NOTE|<text>

Your own claims (an issue-claim with your AOS_AGENT) never stop you, so a
second PR of yours on the same issue claims it too.

Exit 0: claimed. Exit 1: a write failed after an earlier write landed; the
NOTE and LINK lines say what stands. Exit 2: usage, or a step failed before
anything was written. Exit 3: a confirmation is needed. What to do after each
exit: pr-protocol references/tags.md, "Issue claims".
"""

from __future__ import annotations

import argparse
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path

from board_core import _FACTS, Instrument, claimant, gh, gh_json, open_prs, refs, run

HERE = Path(__file__).resolve().parent
AOS_TAG = os.environ.get("AOS_TAG_SH") or str(HERE / "aos-tag.sh")
BASE = (_FACTS.get("AOS_BASE_BRANCH") or ["main"])[0]
SIGNATURE = re.compile(r"^\S+\[[^]]+\]@\S+$")
CLOSES = re.compile(r"(?i)\b(?:close[sd]?|fix(?:e[sd])?|resolve[sd]?):?\s+#(\d+)")
LANE = re.compile(r"^[a-z0-9-]+$")


class Wrote(Exception):
    """A write failed after an earlier one landed: exit 1, not 2."""


def holders(issue: int, prs: list[dict], mine: int | None) -> list[tuple[int, str]]:
    """Other seats' open PRs that link the issue. Your own claims never stop you."""
    me = os.environ["AOS_AGENT"]
    found = [(p["number"], claimant(issue, p["number"])) for p in prs if issue in p["refs"] and p["number"] != mine]
    return sorted((n, by) for n, by in found if by != me)


def link_lines(word: str, issues: list[int]) -> str:
    return "\n".join(f"{word} #{n}" for n in issues)


def write_tmp(text: str) -> str:
    fd, path = tempfile.mkstemp(prefix="aos-claim.", suffix=".md")
    with os.fdopen(fd, "w", encoding="utf-8") as f:
        f.write(text)
    return path


def set_body(pr: int, body: str) -> None:
    path = write_tmp(body)
    try:
        gh("pr", "edit", str(pr), "--body-file", path)
    finally:
        os.unlink(path)


def pr_body(pr: int) -> str:
    return gh_json("pr", "view", str(pr), "--json", "body")["body"] or ""


def reusable(branch: str, base: str) -> bool:
    """True if a run whose create failed left this branch; refuse a branch in use.

    Reusable means one empty commit whose parent is on the base branch: an
    empty tip over work commits would carry that work into the draft.
    """
    line = run(["git", "ls-remote", "origin", f"refs/heads/{branch}"]).split()
    if not line:
        return False
    rows = gh_json("pr", "list", "--head", branch, "--state", "open", "--json", "number")
    if rows:
        n = rows[0]["number"]
        raise Instrument(
            f"#{n} is open on {branch}. If it is your draft, re-run with --pr {n}; otherwise pick another --branch"
        )
    tip = line[0]
    run(["git", "fetch", "-q", "origin", tip])
    parents = run(["git", "rev-list", "--parents", "-n", "1", tip]).split()[1:]
    if len(parents) == 1:
        trees = run(["git", "rev-parse", f"{tip}^{{tree}}", f"{tip}^^{{tree}}"]).split()
        on_base = subprocess.run(["git", "merge-base", "--is-ancestor", parents[0], f"origin/{base}"]).returncode == 0
        if trees[0] == trees[1] and on_base:
            return True
    raise Instrument(f"{branch} holds other work; pick another --branch")


def open_draft(issues: list[int], args, titles: dict[int, str], reuse: bool, lane: str) -> int:
    body = link_lines("Refs" if args.refs else "Closes", issues) + "\n"
    if args.body_file:
        body += "\n" + Path(args.body_file).read_text(encoding="utf-8").strip() + "\n"
    if reuse:
        print(f"NOTE|reusing {args.branch}")
    else:
        tree = run(["git", "rev-parse", f"origin/{args.base}^{{tree}}"]).strip()
        parent = run(["git", "rev-parse", f"origin/{args.base}"]).strip()
        # No link word in the message: a commit that says Closes closes on merge,
        # whatever the body says (check-closing-intent.sh).
        msg = "chore: open the draft for " + ", ".join(f"issue {n}" for n in issues)
        sha = run(["git", "commit-tree", tree, "-p", parent, "-m", msg]).strip()
        run(["git", "push", "-q", "origin", f"{sha}:refs/heads/{args.branch}"])
        print(f"NOTE|pushed {args.branch}")
    path = write_tmp(body)
    label = ["--label", f"lane:{lane}"] if lane else []
    try:
        out = gh(
            "pr", "create", "--draft", "--base", args.base, "--head", args.branch,
            "--title", args.title or titles[issues[0]], "--body-file", path, *label,
        )  # fmt: skip
    except Instrument as exc:
        raise Wrote(f"{exc}; the branch {args.branch} stands with no PR; re-run the same command") from exc
    finally:
        os.unlink(path)
    url = out.strip().splitlines()[-1]
    print(f"LINK|{url}")
    return int(url.rstrip("/").rsplit("/", 1)[1])


def link_pr(pr: int, issues: list[int], word: str) -> str:
    cur = gh_json("pr", "view", str(pr), "--json", "state,body,url")
    if cur["state"] != "OPEN":
        raise Instrument(f"PR #{pr} is {cur['state']}, not open")
    body = cur["body"] or ""
    have = {int(n) for n in CLOSES.findall(body)} if word == "Closes" else refs(body)
    missing = [n for n in issues if n not in have]
    added = ""
    if missing:
        added = link_lines(word, missing)
        set_body(pr, body.rstrip() + "\n\n" + added + "\n")
        try:
            back = pr_body(pr)
        except Instrument as exc:
            raise Wrote(f"{exc}; the links to {missing} were written to #{pr}") from exc
        lost = [n for n in missing if n not in refs(back)]
        if lost:
            raise Wrote(f"PR #{pr} lost the link to {lost} on read-back: another seat edited its body")
    print(f"LINK|{cur['url']}")
    return added


def unlink_pr(pr: int, added: str) -> bool:
    """Take back the block link_pr appended, only if it is still the body's end."""
    body = pr_body(pr).rstrip()
    if not body.endswith("\n\n" + added):
        return False
    set_body(pr, body[: -len("\n\n" + added)] + "\n")
    return True


def post_claim(issue: int, pr: int, old: list[tuple[int, str]]) -> str:
    text = f"Claimed for #{pr}. To release it, close #{pr} or take #{issue} out of its body."
    if old:
        text += "\n\nTakes over from " + ", ".join(f"#{n} ({by})" for n, by in old) + "."
    path = write_tmp(text + "\n")
    cmd = [AOS_TAG, str(issue), "issue-claim", "--pr", str(pr), "--body-file", path]
    # The tag has one for= field; the body names every old holder.
    sig = next((by for _, by in old if SIGNATURE.match(by)), None)
    if sig:
        cmd += ["--for", sig]
    p = subprocess.run(cmd, capture_output=True, text=True)
    os.unlink(path)
    if p.returncode != 0:
        raise Wrote(f"aos-tag.sh failed on #{issue}: {(p.stderr or p.stdout).strip()}")
    return p.stdout.strip()


def back_out(args, pr: int, added: str) -> None:
    if args.pr:
        if not added:
            print(f"NOTE|#{pr} already linked these issues; nothing to take back")
        elif unlink_pr(pr, added):
            print(f"NOTE|took the new links back out of #{pr}")
        else:
            raise Wrote(f"#{pr}'s body changed after the edit; take out by hand: {added!r}")
    else:
        gh(
            "pr",
            "close",
            str(pr),
            "--delete-branch",
            "--comment",
            "Closed: another claim on the same issue landed first.",
        )
        print(f"NOTE|closed the new draft #{pr}")


def claim(args) -> int:
    issues = list(dict.fromkeys(args.issues))
    titles = {}
    lanes = set()
    for n in issues:
        row = gh_json("issue", "view", str(n), "--json", "state,title,labels")
        if row["state"] != "OPEN":
            print(f"NOTE|#{n} is {row['state']}; nothing to claim")
            return 2
        titles[n] = row["title"]
        lanes |= {lab["name"][5:] for lab in row.get("labels") or [] if lab["name"].startswith("lane:")}
    lanes.discard("")
    lane = args.lane or (next(iter(lanes)) if len(lanes) == 1 else "")
    if args.lane:
        # Before any write: a missing label fails pr create after the push.
        p = subprocess.run(["gh", "api", f"repos/{{owner}}/{{repo}}/labels/lane%3A{args.lane}"],
                           capture_output=True, text=True)  # fmt: skip
        if p.returncode != 0:
            if "404" in p.stderr or "Not Found" in p.stderr:
                raise Instrument(f"no label lane:{args.lane} in this repo; "
                                 f"create it (gh label create lane:{args.lane}) or fix --lane")  # fmt: skip
            raise Instrument(f"cannot read the label lane:{args.lane}: {p.stderr.strip()[:200]}")

    reuse = False
    if args.branch:
        # The explicit refspec updates origin/<base> even in a checkout whose
        # fetch refspec does not cover that branch.
        run(["git", "fetch", "-q", "origin", f"+refs/heads/{args.base}:refs/remotes/origin/{args.base}"])
        reuse = reusable(args.branch, args.base)
    prs = open_prs()
    old = {n: holders(n, prs, args.pr) for n in issues}
    seen = {n: {p for p, _ in old[n]} for n in issues}
    if any(old.values()) and not args.takeover:
        for n in issues:
            for p, by in old[n]:
                print(f"TAKEN|{n}|pr={p}|by={by}")
        return 3

    if args.pr:
        pr, added = args.pr, link_pr(args.pr, issues, "Closes" if args.closes else "Refs")
    else:
        pr, added = open_draft(issues, args, titles, reuse, lane), ""
        if args.branch and not lane and lanes:
            print(f"NOTE|no lane label: the issues name lanes {', '.join(sorted(lanes))}; "
                  f"add one with gh pr edit {pr} --add-label lane:<x>")  # fmt: skip

    try:
        if not args.takeover:
            # Two seats can pass the check above at once, so read again. A
            # holder that is new since the first read landed at the same time.
            # A new draft yields to an older PR; an edit of an open PR yields
            # to any new holder. Both may yield: then re-run.
            prs = open_prs()
            new = {n: [p for p, _ in holders(n, prs, pr) if p not in seen[n]] for n in issues}
            lost = {n: [p for p in h if args.pr or p < pr] for n, h in new.items()}
            lost = {n: h for n, h in lost.items() if h}
            if lost:
                for n, h in lost.items():
                    print(f"COLLISION|{n}|pr={h[0]}")
                try:
                    back_out(args, pr, added)
                except (Instrument, Wrote) as exc:
                    print(f"NOTE|{exc}")
                    what = f"take its lines out of #{pr}" if args.pr else f"close the draft #{pr}"
                    print(f"NOTE|this claim lost the race; {what} by hand, then stop")
                    return 1
                return 3

        for n in issues:
            cid = post_claim(n, pr, old[n])
            print(f"CLAIMED|{n}|pr={pr}|tag={cid}")
            for p, by in old[n]:
                who = by if by != "none" else "the seat"
                print(f"NOTE|tell {who} on #{p} that #{n} moved to #{pr}")
    except (Instrument, Wrote) as exc:
        print(f"NOTE|{exc}")
        print(f"NOTE|#{pr} stands; re-run with --pr {pr} to finish the claim")
        return 1
    return 0


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(prog="aos-claim-issue.py", description=__doc__.split("\n\n")[0])
    ap.add_argument("issues", nargs="+", type=int)
    where = ap.add_mutually_exclusive_group(required=True)
    where.add_argument("--branch", help="open a draft PR on this branch")
    where.add_argument("--pr", type=int, help="link the issues to this open PR")
    ap.add_argument("--base", help="--branch: cut the draft on this branch and open it against it "
                    "(default: AOS_BASE_BRANCH)")  # fmt: skip
    ap.add_argument("--title", help="the draft's title (default: the first issue's)")
    ap.add_argument("--body-file", help="the rest of the draft's body")
    ap.add_argument("--refs", action="store_true", help="the draft says Refs, not Closes: a line-only claim")
    ap.add_argument("--closes", action="store_true", help="--pr: append Closes, not Refs")
    ap.add_argument("--lane", help="--branch: label the draft lane:<x> (default: the issues' one lane label)")
    ap.add_argument("--takeover", action="store_true", help="claim issues another open PR links")
    args = ap.parse_args(argv)
    if args.pr and (args.title or args.body_file or args.refs):
        ap.error("--title, --body-file and --refs go with --branch; --pr appends Refs unless --closes")
    if args.pr and args.base:
        ap.error("--base goes with --branch; --pr links a PR that already has its base")
    if args.pr and args.lane:
        ap.error("--lane goes with --branch; label an open PR with gh pr edit")
    if args.lane and not LANE.match(args.lane):
        ap.error(f"--lane must be lowercase letters, digits, hyphens: {args.lane}")
    args.base = args.base or BASE
    if args.branch and args.closes:
        ap.error("--closes goes with --pr; a new draft says Closes unless --refs")
    for var in ("AOS_AGENT", "AOS_SKILL"):
        if not os.environ.get(var):
            ap.error(f"{var} unset: mint your signature first (pr-protocol, Signatures)")
    try:
        rc = claim(args)
        if rc == 0 and os.environ.get("T3CODE_THREAD_ID"):
            # Best effort: a title mark that cannot be read never fails a claim.
            out = subprocess.run([str(Path(__file__).resolve().parent / "t3-thread.py"), "start"],
                                 capture_output=True, text=True)  # fmt: skip
            sys.stdout.write(out.stdout)
        return rc
    except Wrote as exc:
        print(f"NOTE|{exc}")
        return 1
    except Instrument as exc:
        print(f"INSTRUMENT|{exc}")
        return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
