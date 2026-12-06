"""aos_transcripts.py: which project dirs are the repo's, what a session's role is, and what it read."""

from __future__ import annotations

import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import aos_transcripts as tx  # noqa: E402


def _write(path: Path, entries: list[dict]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("\n".join(json.dumps(e) for e in entries) + "\n")


def _turn(mid: str, ts: str, skill: str | None = None, tool: dict | None = None, **usage: int) -> dict:
    u = {"input_tokens": 0, "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0, "output_tokens": 0} | usage
    e = {"type": "assistant", "timestamp": ts, "promptCacheRequested": "5m",
         "message": {"id": mid, "model": "claude-x", "usage": u, "content": [tool or {"type": "text", "text": "."}]}}
    if skill:
        e["attributionSkill"] = skill
    return e


def test_role_reads_a_subagents_own_dispatch_before_its_parents_skill_and_counts_dispatches():
    sub = tx.Stats(agent_type="general-purpose", description="review round 2", title="PR Coordinator: Lane: Dev")
    sub.skill_usage["pr-coordinator"]["turns"] = 9  # attributionSkill is the parent's
    assert sub.role() == "pr-review-subagent"
    for n, role in ((3, "pr-coordinator"), (2, "other")):
        st = tx.Stats()
        st.tools["mcp__t3-code__delegate_task"] = n
        assert st.role() == role, n


def test_a_cache_write_after_a_gap_is_a_rebuild_only_past_the_ttl_it_asked_for(tmp_path: Path):
    for ttl, rebuilds in (("5m", 1), ("1h", 0)):
        f = tmp_path / f"{ttl}.jsonl"
        turns = [_turn("a", "2026-11-18T01:00:00Z"), _turn("b", "2026-11-18T01:30:00Z", cache_creation_input_tokens=40_000)]
        for e in turns:
            e["promptCacheRequested"] = ttl
        _write(f, turns)
        assert len(tx.read_stats(f).rebuilds) == rebuilds, ttl


def test_repo_rel_names_a_file_the_same_from_any_checkout(tmp_path: Path):
    root = tmp_path / "myrepo"
    for read in (f"{root.resolve()}/docs/a.md", f"{root.resolve()}/.claude/worktrees/x/docs/a.md",
                 "/home/u/.t3/worktrees/myrepo/abc/docs/a.md"):  # fmt: skip
        assert tx.repo_rel(read, root) == "docs/a.md", read
    # A repo whose AOS_WORKTREE_ROOT is elsewhere.
    assert tx.repo_rel(f"{root.resolve()}/trees/x/docs/a.md", root, "trees") == "docs/a.md"


def test_repo_rel_anchors_the_worktree_root_at_the_checkout(tmp_path: Path):
    root = tmp_path / "myrepo"
    # `trees` is the worktree root; a `trees` directory inside the repo is an ordinary path.
    assert tx.repo_rel(f"{root.resolve()}/docs/trees/guide.md", root, "trees") == "docs/trees/guide.md"
    # And a tree of another checkout is no tree of this one.
    assert tx.repo_rel("/elsewhere/trees/x/docs/a.md", root, "trees") == "/elsewhere/trees/x/docs/a.md"


def test_repo_dirs_skip_a_sibling_and_bash_reads_skip_writes(tmp_path: Path, monkeypatch):
    projects = tmp_path / "p"
    root = tmp_path / "w" / "repo"
    own = tx.slug(str(root.resolve()))
    for name in (own, own + "--claude-worktrees-x", own + "-old", own + "-docs", "-home--t3-worktrees-repo-t3-1"):
        (projects / name).mkdir(parents=True)
    # Same slug shape: the cwd each records tells a subdirectory from a sibling repo.
    _write(projects / (own + "-docs") / "a.jsonl", [{"type": "user", "cwd": f"{root.resolve()}/docs"}])
    _write(projects / (own + "-old") / "b.jsonl", [{"type": "user", "cwd": f"{root.resolve()}-old"}])
    monkeypatch.setenv("CLAUDE_PROJECTS_DIR", str(projects))
    names = {d.name for d in tx.repo_project_dirs(root)}
    assert names == {own, own + "--claude-worktrees-x", own + "-docs", "-home--t3-worktrees-repo-t3-1"}, names
    assert tx.bash_reads("sed -i.bak 's/a/b/' docs/a.md; cat > docs/b.md; cat docs/c.md") == ["docs/c.md"]


def test_a_cache_write_with_no_ttl_breakdown_counts_as_5m(tmp_path):
    import json as _json
    import sys as _sys
    _sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
    import aos_transcripts as _tx
    path = tmp_path / "s.jsonl"
    path.write_text(_json.dumps({"type": "assistant", "timestamp": "2026-11-19T00:00:00Z", "message": {
        "id": "m1", "usage": {"input_tokens": 1, "cache_creation_input_tokens": 40, "output_tokens": 1}}}) + "\n")
    assert dict(_tx.read_stats(path).ttl) == {"5m": 1}
