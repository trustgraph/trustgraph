#!/usr/bin/env python3
"""Build the factory's agent-run provenance for a merged PR.

Standard library only. Three subcommands, used by
.github/workflows/provenance.yml (see docs/dogfood-trust-graph.md):

  statement  `gh pr view --json ...` output -> in-toto Statement v1 (JSON)
  atom       statement -> unsigned Trust Atom about the PR, carrying the
             statement in `extra` (pipe it to `trust sign`)
  comment    statement + signed credential + `trust verify` output -> the
             markdown PR comment

Everything read from the PR is data. Facts GitHub reports (merge commit,
merger, checks, labels) are kept apart from what the agent *claims* in the PR
body and commit trailers (model, factory version, run URL), which nobody has
checked.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys
from datetime import datetime, timezone

GH_FIELDS = (
    "number,url,title,state,isCrossRepository,mergedAt,mergedBy,mergeCommit,"
    "headRefOid,headRefName,baseRefName,author,labels,closingIssuesReferences,"
    "statusCheckRollup,reviews,commits,body,createdAt"
)
STATEMENT_TYPE = "https://in-toto.io/Statement/v1"
PREDICATE_TYPE = (
    "https://github.com/harlantwood/factory/blob/main/docs/dogfood-trust-graph.md"
    "#agent-run-v01"
)
ATOM_CONTENT = "factory:pr"
CLASS_LABEL_PREFIX = "class:"
PASSED = {"SUCCESS"}
SKIPPED = {"NEUTRAL", "SKIPPED"}


def die(msg: str) -> None:
    print(f"provenance.py: {msg}", file=sys.stderr)
    sys.exit(2)


def canonical(obj) -> str:
    """Stable JSON text: sorted keys, no whitespace."""
    return json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=False)


def load(path: str):
    with open(path, encoding="utf-8") as f:
        return json.load(f)


def login(user) -> str | None:
    return (user or {}).get("login") or None


# ---------------------------------------------------------------- statement


def checks(rollup: list) -> dict:
    """Split the PR's status check rollup into passed / not passed."""
    passed, not_passed = [], []
    for c in rollup or []:
        if c.get("__typename") == "StatusContext":
            name, result, url, workflow = c.get("context"), c.get("state"), c.get("targetUrl"), None
        else:  # CheckRun
            name, result, url, workflow = (
                c.get("name"), c.get("conclusion") or c.get("status"),
                c.get("detailsUrl"), c.get("workflowName") or None,
            )
        entry = {"name": name, "result": result, "url": url}
        if workflow:
            entry["workflow"] = workflow
        (passed if result in PASSED else not_passed).append(entry)
    key = lambda e: (e.get("workflow") or "", e["name"] or "")  # noqa: E731
    return {"passed": sorted(passed, key=key), "notPassed": sorted(not_passed, key=key)}


def agent_claims(pr: dict, repo: str) -> dict:
    """What the agent wrote about itself (PR header, commit trailers). Unverified."""
    body = pr.get("body") or ""
    messages = "\n".join(c.get("messageBody") or "" for c in pr.get("commits") or [])
    claims: dict = {}
    if m := re.search(r"model `([^`\n]{1,100})`", body):
        claims["model"] = m.group(1)
    if m := (re.search(r"`factory-core ([^`\s]{1,40})`", body)
             or re.search(r"^Assisted-by: .*\(factory-core ([^)\s]{1,40})\)", messages, re.M)):
        claims["factoryVersion"] = m.group(1)
    runs = re.findall(r"^Factory-Run: (\S{1,300})", messages, re.M)
    if not runs and (m := re.search(r"\brun (https://[^\s)]{1,300})", body)):
        runs = [m.group(1)]
    if runs:
        run = runs[-1]
        claims["runUrl"] = run
        prefix = f"https://github.com/{repo}/actions/runs/"
        claims["runUrlInThisRepo"] = run.startswith(prefix) and run[len(prefix):].split("/")[0].isdigit()
    return claims


def build_statement(pr: dict, *, repo: str, factory_repo: str, factory_ref: str,
                    factory_did: str, signer_run_url: str | None, trust_rev: str | None,
                    require_label: str | None) -> dict:
    if pr.get("state") != "MERGED":
        die(f"PR #{pr.get('number')} is {pr.get('state')}, not MERGED; refusing")
    if pr.get("isCrossRepository"):
        die(f"PR #{pr.get('number')} comes from a fork; factory PRs never do; refusing")
    labels = sorted(lbl["name"] for lbl in pr.get("labels") or [])
    if require_label and require_label not in labels:
        die(f"PR #{pr.get('number')} lacks the '{require_label}' label; refusing")
    merge_sha = (pr.get("mergeCommit") or {}).get("oid")
    if not merge_sha or not re.fullmatch(r"[0-9a-f]{40}", merge_sha):
        die("PR has no merge commit sha")

    classes = [lbl[len(CLASS_LABEL_PREFIX):] for lbl in labels if lbl.startswith(CLASS_LABEL_PREFIX)]
    approvers = sorted({login(r.get("author")) for r in pr.get("reviews") or []
                        if r.get("state") == "APPROVED" and login(r.get("author"))})
    predicate = {
        "factory": {"repository": factory_repo, "ref": factory_ref, "did": factory_did},
        "pullRequest": {
            "url": pr["url"],
            "number": pr["number"],
            "title": pr.get("title"),
            "author": login(pr.get("author")),
            "headRef": pr.get("headRefName"),
            "headSha": pr.get("headRefOid"),
            "baseRef": pr.get("baseRefName"),
            "createdAt": pr.get("createdAt"),
            "mergedAt": pr.get("mergedAt"),
            "labels": labels,
        },
        "issues": sorted(i["url"] for i in pr.get("closingIssuesReferences") or [] if i.get("url")),
        "taskClass": classes[0] if len(classes) == 1 else None,
        "checks": checks(pr.get("statusCheckRollup")),
        "review": {"mergedBy": login(pr.get("mergedBy")), "approvedBy": approvers},
        "agentClaims": agent_claims(pr, repo),
        "signer": {"workflowRunUrl": signer_run_url, "trustCliRev": trust_rev},
    }
    return {
        "_type": STATEMENT_TYPE,
        "subject": [{
            "name": f"https://github.com/{repo}/commit/{merge_sha}",
            "digest": {"gitCommit": merge_sha},
        }],
        "predicateType": PREDICATE_TYPE,
        "predicate": predicate,
    }


# --------------------------------------------------------------------- atom


def build_atom(statement: dict, *, factory_did: str, timestamp: str | None) -> dict:
    """An unsigned Trust Atom: factory -> PR URL, content factory:pr, value 1.

    `trust` only accepts strings in `extra`, so the statement rides along as
    canonical JSON text plus its sha256. The eddsa-jcs-2022 proof covers
    `extra`, so the statement is signed with the atom.
    """
    text = canonical(statement)
    pred = statement["predicate"]
    extra = {
        "predicateType": statement["predicateType"],
        "provenance": text,
        "provenanceSha256": hashlib.sha256(text.encode("utf-8")).hexdigest(),
        "mergeCommit": statement["subject"][0]["digest"]["gitCommit"],
        "factoryRef": pred["factory"]["ref"],
    }
    if pred.get("taskClass"):
        extra["taskClass"] = pred["taskClass"]
    return {
        "source": factory_did,
        "target": pred["pullRequest"]["url"],
        "content": ATOM_CONTENT,
        "value": "1",
        "timestamp": timestamp or datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "extra": extra,
    }


# ------------------------------------------------------------------ comment


def fenced(text: str, lang: str = "json") -> str:
    """Fence `text` so no backtick run inside it can close the block."""
    longest = max((len(m) for m in re.findall(r"`+", text)), default=0)
    fence = "`" * max(3, longest + 1)
    return f"{fence}{lang}\n{text}\n{fence}"


def build_comment(statement: dict, credential: dict, verify: dict, artifact: str | None) -> str:
    pred = statement["predicate"]
    sha = statement["subject"][0]["digest"]["gitCommit"]
    ok = verify.get("valid") is True
    passed = ", ".join(f"`{c['name']}`" for c in pred["checks"]["passed"]) or "none"
    lines = [
        "<!-- factory-provenance -->",
        "### Factory provenance",
        "",
        f"The factory's key `{credential.get('issuer')}` signed a Trust Atom about this PR, "
        f"carrying an agent-run statement for merge commit `{sha}`.",
        "",
        f"- `trust verify`: **{'valid' if ok else 'INVALID'}**"
        + (f", atom id `{verify.get('id')}`" if ok else f": {verify.get('error')}"),
        f"- Merged by: `{pred['review']['mergedBy'] or 'unknown'}`",
        f"- Checks passed: {passed}",
        f"- Factory ref: `{pred['factory']['ref']}`",
    ]
    run_url = pred["signer"].get("workflowRunUrl") or ""
    if artifact and run_url.startswith("https://"):
        lines.append(f"- Artifact: `{artifact}` on the [signing run]({run_url})")
    elif artifact:
        lines.append(f"- Artifact: `{artifact}`")
    lines += [
        "",
        "<details><summary>Signed credential (W3C VC 2.0, <code>eddsa-jcs-2022</code>)</summary>",
        "",
        fenced(json.dumps(credential, indent=2, ensure_ascii=False)),
        "",
        "Check it yourself: save it as `credential.json` and run `trust verify credential.json`.",
        "</details>",
        "",
        "<details><summary>Agent-run statement (in-toto Statement v1)</summary>",
        "",
        fenced(json.dumps(statement, indent=2, ensure_ascii=False)),
        "",
        "`agentClaims` is what the agent wrote about itself; nobody has checked it.",
        "</details>",
        "",
        "Rate the factory's work: see "
        "[dogfood-trust-graph.md](https://github.com/harlantwood/factory/blob/main/docs/dogfood-trust-graph.md#rate-the-factory).",
    ]
    return "\n".join(lines) + "\n"


# --------------------------------------------------------------------- main


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)

    s = sub.add_parser("statement", help="gh pr view JSON -> in-toto statement")
    s.add_argument("--pr-json", required=True, help=f"output of: gh pr view N --json {GH_FIELDS}")
    s.add_argument("--repo", required=True, help="owner/name of the product repo")
    s.add_argument("--factory-repo", default="harlantwood/factory")
    s.add_argument("--factory-ref", required=True)
    s.add_argument("--factory-did", required=True)
    s.add_argument("--signer-run-url")
    s.add_argument("--trust-rev")
    s.add_argument("--require-label", default="ai-generated", help="'' to skip")

    a = sub.add_parser("atom", help="statement -> unsigned Trust Atom (for `trust sign`)")
    a.add_argument("--statement", required=True)
    a.add_argument("--factory-did", required=True)
    a.add_argument("--timestamp", help="RFC 3339; default now")

    c = sub.add_parser("comment", help="render the PR comment")
    c.add_argument("--statement", required=True)
    c.add_argument("--credential", required=True)
    c.add_argument("--verify", required=True, help="one line of `trust verify` output")
    c.add_argument("--artifact")

    sub.add_parser("gh-fields", help="print the --json fields to pass to gh pr view")

    args = ap.parse_args(argv)
    if args.cmd == "gh-fields":
        print(GH_FIELDS)
    elif args.cmd == "statement":
        if not re.fullmatch(r"did:key:z[1-9A-HJ-NP-Za-km-z]+", args.factory_did):
            die(f"not a did:key: {args.factory_did!r}")
        st = build_statement(
            load(args.pr_json), repo=args.repo, factory_repo=args.factory_repo,
            factory_ref=args.factory_ref, factory_did=args.factory_did,
            signer_run_url=args.signer_run_url, trust_rev=args.trust_rev,
            require_label=args.require_label or None,
        )
        print(json.dumps(st, indent=2, ensure_ascii=False))
    elif args.cmd == "atom":
        st = load(args.statement)
        if st["predicate"]["factory"]["did"] != args.factory_did:
            die("statement names a different factory DID than the signing key")
        print(canonical(build_atom(st, factory_did=args.factory_did, timestamp=args.timestamp)))
    elif args.cmd == "comment":
        with open(args.verify, encoding="utf-8") as f:
            verify = json.loads(f.readline())
        sys.stdout.write(build_comment(load(args.statement), load(args.credential), verify, args.artifact))
    return 0


if __name__ == "__main__":
    sys.exit(main())
