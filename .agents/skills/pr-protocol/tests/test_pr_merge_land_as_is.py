"""`pr-merge-land.sh` with no `--bring-forward`: a signed-off PR that GitHub
reports conflict-free merges as it is (docs/agents/pr-merge.md, "Merge
economy"). No update-branch, no verify, no ci-signoff run; the merge is pinned
to the signoff head."""
from __future__ import annotations

import os
from pathlib import Path

from merge_land_harness import H0, H1, _result, _status

AS_IS = [_status()]
# A base that changed a generated path since the signoff head's merge base: the
# narrow rule (#52) stops as the strict one does. Not one of the PR's own paths.
BASE_GEN = ["apps/admin/src/generated/routes.ts"]


def _writes(calls):
    return [c for c in calls if c.startswith(("gh pr update-branch", "gh pr edit", "verify ", "tag "))]


def test_a_conflict_free_pr_merges_as_it_is_on_the_signoff_head(land):
    proc, out, calls, handoff = land(as_is=True, status=AS_IS)
    assert proc.returncode == 0, out
    assert _result(out).startswith("RESULT: LANDED"), out
    assert f"gh pr merge 7 --merge --match-head-commit {H0}" in calls, calls
    assert not _writes(calls), "the as-is path brings nothing forward and runs no CI"
    assert "LANDED" in handoff.read_text()


def test_the_as_is_path_still_refuses_what_aos_status_refuses(land):
    proc, out, calls, _ = land(as_is=True, status=[_status(ready="no open finding 9")])
    assert proc.returncode == 1, out
    assert "open finding" in _result(out)
    assert not [c for c in calls if c.startswith(("gh pr merge", "gh pr view 7 --json mergeable"))]


def test_the_as_is_path_still_stops_on_notes_since_signoff(land):
    proc, out, calls, _ = land(as_is=True, status=[_status(notes="1 untagged (id 9)")])
    assert proc.returncode == 1, out
    assert "--notes-read" in _result(out)
    assert not [c for c in calls if c.startswith("gh pr merge")]


def test_the_as_is_path_still_runs_the_t3_guard_first(land):
    proc, out, calls, _ = land(as_is=True, status=AS_IS, t3=(1, "T3|pin|t-main\nGUARD|stop|x"))
    assert proc.returncode == 1, out
    assert not [c for c in calls if c.startswith(("status", "gh pr merge"))]


def test_a_head_that_is_not_the_signoff_head_is_never_merged_as_is(land):
    proc, out, calls, _ = land(as_is=True, head=H1, status=AS_IS)
    assert proc.returncode == 1, out
    assert "not the signoff head" in _result(out)
    assert not [c for c in calls if c.startswith("gh pr merge")]


def test_a_conflict_github_reports_reopens_naming_the_paths_and_merges_nothing(land):
    proc, out, calls, _ = land(as_is=True, status=AS_IS, mergeable=["CONFLICTING"],
                               scope_out="RESULT: AUTHOR a.py b.py")
    assert proc.returncode == 1, out
    assert "textual conflict" in _result(out) and "a.py b.py" in _result(out)
    tags = [c for c in calls if c.startswith("tag ")]
    assert len(tags) == 1 and " 7 reopen " in tags[0], calls
    assert "conflicts with main" in tags[0], "the reopen carries the sweep's wire token"
    assert "scope --scope " + H0 in " ".join(calls), calls
    assert not [c for c in calls if c.startswith(("gh pr merge", "gh pr update-branch"))]


def test_a_conflict_the_local_replay_cannot_see_names_the_merge_route(land):
    proc, out, calls, _ = land(as_is=True, status=AS_IS, mergeable=["CONFLICTING"],
                               scope_out="RESULT: NONE")
    assert proc.returncode == 1, out
    assert "GitHub's merge is not git's" in _result(out)
    assert not [c for c in calls if c.startswith(("tag ", "gh pr merge"))]


def test_unknown_while_github_computes_is_polled_then_merges(land):
    proc, out, calls, _ = land(as_is=True, status=AS_IS, mergeable=["UNKNOWN", "MERGEABLE"])
    assert proc.returncode == 0, out
    assert calls.count("gh pr view 7 --json mergeable --jq .mergeable") == 2, calls


def test_unknown_that_never_settles_is_instrument_and_merges_nothing(land):
    proc, out, calls, _ = land(as_is=True, status=AS_IS, mergeable=["UNKNOWN"])
    assert proc.returncode == 2, out
    assert "UNKNOWN" in _result(out)
    assert not [c for c in calls if c.startswith(("tag ", "gh pr merge"))]


def test_a_broken_or_unplaceable_mergeable_read_is_instrument(land):
    for answer in (["error"], ["SOMETHING"]):
        proc, out, calls, _ = land(as_is=True, status=AS_IS, mergeable=answer)
        assert proc.returncode == 2, (answer, out)
        assert not [c for c in calls if c.startswith(("tag ", "gh pr merge"))], answer


def test_a_merge_github_refuses_after_the_read_stops(land):
    # The base moved between the read and the merge, or the head did: the pin
    # makes GitHub refuse, and step 7 reads the forge before deciding.
    proc, out, calls, _ = land(as_is=True, status=AS_IS, moves_before_merge="e" * 40)
    assert proc.returncode == 1, out
    assert "merge failed" in _result(out)


def test_a_gate_runs_on_the_signoff_head_on_the_as_is_path(land, tmp_path, monkeypatch):
    gate = tmp_path / "gate.sh"
    gate.write_text('#!/usr/bin/env bash\nprintf "gate %s\\n" "$*" >> "$FAKE_LOG"\necho "RESULT: OK"\n')
    gate.chmod(0o755)
    monkeypatch.setenv("PR_MERGE_GATES", str(gate))
    proc, out, calls, _ = land("--gate", "just x", as_is=True, status=AS_IS)
    assert proc.returncode == 0, out
    assert f"gate 7 {H0} just x" in calls, calls
    assert not _writes(calls)


def test_resume_takes_the_bring_forward_path(land):
    # Only a bring-forward leaves a head to resume from.
    proc, out, calls, _ = land("--resume", as_is=True,
                               status=[_status(ready="no pushed since signoff"), _status(),
                                       _status(head=H1, ci="SUCCESS")],
                               head=H1, update=[{"rc": 0, "out": "✓ PR branch is already up-to-date"}])
    assert proc.returncode == 0, out
    assert "gh pr update-branch 7" in calls
    assert not [c for c in calls if "mergeable" in c]


def test_a_generated_file_on_a_head_behind_its_base_stops_citing_the_rule(land):
    gen = ["apps/web/src/generated/views.ts", "apps/web/ui/views/home/board.ts"]
    proc, out, calls, _ = land(as_is=True, status=AS_IS, files=gen, compare="diverged", main_delta=BASE_GEN)
    assert proc.returncode == 1, out
    res = _result(out)
    assert "generated-file rule" in res and "apps/web/src/generated/views.ts" in res and "board.ts" not in res, res
    assert not [c for c in calls if c.startswith(("tag ", "gh pr merge"))], calls
    # The same files on a head that already holds the base tip merge as is; a
    # generated folder's test file and a non-generated file never trip it.
    proc, out, calls, _ = land(as_is=True, status=AS_IS, files=gen, compare="ahead")
    assert proc.returncode == 0, out
    proc, out, calls, _ = land(as_is=True, status=AS_IS, compare="diverged",
                               files=["apps/web/src/generated/wiki-tools.unit.test.ts", "README.md"])
    assert proc.returncode == 0, out
    assert not [c for c in calls if "/compare/" in c], "no generated path, no compare"


def test_the_generated_guard_compares_the_prs_own_base_with_the_signoff_head(land):
    # `behind` stops like `diverged`; the appx artifacts count; the compare is
    # <baseRefName>...<signoff head>; an answer it cannot place never merges.
    for path in ("services/app-host/modules/m.js", "services/app-host/templates/t.html"):
        proc, out, calls, _ = land(as_is=True, status=AS_IS, files=[path], compare="behind", pr_base="rel",
                                   main_delta=BASE_GEN)
        assert proc.returncode == 1 and "generated-file rule" in _result(out), (path, out)
        assert f"compare/rel...{H0}" in " ".join(calls), calls
        assert not [c for c in calls if c.startswith(("tag ", "gh pr merge"))], calls
    proc, out, calls, _ = land(as_is=True, status=AS_IS, files=["apps/x/src/generated/a.ts"], compare="")
    assert proc.returncode == 2, out
    assert not [c for c in calls if c.startswith("gh pr merge")], calls


def test_a_file_renamed_out_of_a_generated_path_stops_like_a_change_to_it(land, tmp_path, monkeypatch):
    # The rename's new path is not generated; its old one is, and the move
    # changes that path too.
    moved = [{"filename": "apps/web/src/views.ts", "previous_filename": "apps/web/src/generated/views.ts"}]
    proc, out, calls, _ = land(as_is=True, status=AS_IS, files=moved, compare="diverged", main_delta=BASE_GEN)
    assert proc.returncode == 1, out
    assert "generated-file rule" in _result(out) and "apps/web/src/generated/views.ts" in _result(out), out
    assert not [c for c in calls if c.startswith(("tag ", "gh pr merge"))], calls
    # A repo whose .aos-pr-skills.env names no generated path never stops on one.
    fixture = Path(os.environ["AOS_PR_SKILLS_ENV"]).read_text()
    bare = tmp_path / "bare.env"
    bare.write_text("".join(ln for ln in fixture.splitlines(True) if not ln.startswith("AOS_GENERATED_")))
    monkeypatch.setenv("AOS_PR_SKILLS_ENV", str(bare))
    proc, out, calls, _ = land(as_is=True, status=AS_IS, files=moved, compare="diverged")
    assert proc.returncode == 0, out
    assert not [c for c in calls if "/compare/" in c], calls


def _asis_ci(tmp_path, monkeypatch, risk="tests/gates/* uv.lock", noci=""):
    fixture = Path(os.environ["AOS_PR_SKILLS_ENV"]).read_text()
    cfg = tmp_path / "asis.env"
    cfg.write_text(fixture + f'AOS_MERGE_ASIS_CI="yes"\nAOS_MERGE_RISK_PATHS="{risk}"\nAOS_MERGE_NOCI_PATHS="{noci}"\n')
    monkeypatch.setenv("AOS_PR_SKILLS_ENV", str(cfg))


def test_with_asis_ci_a_pr_of_noci_files_merges_as_it_is_with_no_run(land, tmp_path, monkeypatch):
    _asis_ci(tmp_path, monkeypatch, noci="docs/* .agents/skills/*/SKILL.md *.md")
    no_run = [_status(ci="ABSENT", jobs="n/a")]
    proc, out, calls, _ = land(as_is=True, status=no_run, files=["docs/a.md", ".agents/skills/x/SKILL.md", "README.md"],
                               main_delta=["docs/a.md"])  # fmt: skip
    assert proc.returncode == 0 and _result(out).startswith("RESULT: LANDED"), out
    assert "no CI run needed" in out and "bringing forward" not in out, out
    # The checkpoint's P0 names these first (the repo's merge policy), so the merger's report must show them.
    assert "with no CI run" in _result(out), out
    assert f"gh pr merge 7 --merge --match-head-commit {H0}" in calls, calls
    assert not [c for c in calls if c.startswith("gh pr update-branch") or "/compare/" in c], calls


def test_with_asis_ci_one_file_outside_the_noci_paths_still_needs_a_run(land, tmp_path, monkeypatch):
    _asis_ci(tmp_path, monkeypatch, noci="docs/* *.md")
    after_bf = _status(head=H1, ci="SUCCESS")
    # A pattern with no `/` names a root-level file only: `src/notes.md` is not one.
    renamed = [{"filename": "docs/b.md", "previous_filename": "src/b.py"}]
    for files in (["docs/a.md", "src/a.py"], ["src/notes.md"], renamed):
        proc, out, calls, _ = land(as_is=True, status=[_status(ci="ABSENT", jobs="n/a"), after_bf], files=files,
                                   main_delta=[])  # fmt: skip
        assert proc.returncode == 0 and "bringing forward: no green CI run" in out, (files, out)
        assert "gh pr update-branch 7" in calls, (files, calls)


def test_with_asis_ci_a_green_disjoint_pr_merges_as_it_is(land, tmp_path, monkeypatch):
    _asis_ci(tmp_path, monkeypatch)
    proc, out, calls, _ = land(as_is=True, status=[_status(ci="SUCCESS", jobs="4")], files=["src/a.py"],
                               main_delta=["src/b.py", "docs/c.md"])
    assert proc.returncode == 0, out
    assert f"gh pr merge 7 --merge --match-head-commit {H0}" in calls, calls
    assert not [c for c in calls if c.startswith("gh pr update-branch")], calls


def test_with_asis_ci_no_green_run_or_an_overlap_brings_forward(land, tmp_path, monkeypatch):
    _asis_ci(tmp_path, monkeypatch)
    after_bf = _status(head=H1, ci="SUCCESS")
    renamed = [{"filename": "src/new.py", "previous_filename": "src/a.py"}]
    cases = (
        ([_status(ci="ABSENT", jobs="n/a"), after_bf], ["src/a.py"], ["src/b.py"], "no green CI run"),
        ([_status(ci="SUCCESS", jobs="4"), after_bf], ["src/a.py"], ["src/a.py"], "src/a.py"),
        ([_status(ci="SUCCESS", jobs="4"), after_bf], ["src/a.py"], ["tests/gates/test_x.py"], "tests/gates/test_x.py"),
        ([_status(ci="SUCCESS", jobs="4"), after_bf], ["src/a.py"], renamed, "src/a.py"),
        ([_status(ci="SUCCESS", jobs="4"), after_bf], ["src/a.py"],
         [f"docs/{i}.md" for i in range(300)], "300 or more files"),
    )
    for status, files, delta, why in cases:
        proc, out, calls, _ = land(as_is=True, status=status, files=files, main_delta=delta)
        assert proc.returncode == 0 and _result(out).startswith("RESULT: LANDED"), (why, out)
        assert "bringing forward: " in out and why in out, (why, out)
        assert "gh pr update-branch 7" in calls, (why, calls)
        assert not [c for c in calls if "mergeable" in c], why


def test_with_asis_ci_a_rename_counts_once_toward_the_300_file_limit(land, tmp_path, monkeypatch):
    _asis_ci(tmp_path, monkeypatch)
    moved = [{"filename": f"docs/new/{i}.md", "previous_filename": f"docs/old/{i}.md"} for i in range(299)]
    proc, out, calls, _ = land(as_is=True, status=[_status(ci="SUCCESS", jobs="4")], files=["src/a.py"], main_delta=moved)
    assert proc.returncode == 0 and _result(out).startswith("RESULT: LANDED"), out
    assert "none of the 299 file(s)" in out and "bringing forward" not in out, out
    assert not [c for c in calls if c.startswith("gh pr update-branch")], calls


def test_with_asis_ci_an_empty_base_delta_merges_as_it_is(land, tmp_path, monkeypatch):
    _asis_ci(tmp_path, monkeypatch)
    proc, out, calls, _ = land(as_is=True, status=[_status(ci="SUCCESS", jobs="4")], files=["src/a.py"], main_delta=[])
    assert proc.returncode == 0, out
    assert "gained no file" in out
    assert not [c for c in calls if c.startswith("gh pr update-branch")], calls


def test_an_asis_ci_value_that_is_neither_on_nor_off_is_instrument(land, tmp_path, monkeypatch):
    fixture = Path(os.environ["AOS_PR_SKILLS_ENV"]).read_text()
    cfg = tmp_path / "typo.env"
    cfg.write_text(fixture + 'AOS_MERGE_ASIS_CI="Yes"\n')
    monkeypatch.setenv("AOS_PR_SKILLS_ENV", str(cfg))
    proc, out, calls, _ = land(as_is=True, status=[_status(ci="SUCCESS", jobs="4")])
    assert proc.returncode == 2 and "AOS_MERGE_ASIS_CI" in _result(out), out
    assert not [c for c in calls if c.startswith("gh pr merge")], calls


def test_without_asis_ci_the_gate_reads_nothing(land):
    proc, out, calls, _ = land(as_is=True, status=AS_IS, main_delta=["src/a.py"], files=["src/a.py"])
    assert proc.returncode == 0, out
    assert not [c for c in calls if "/compare/" in c], calls


def test_the_as_is_path_reads_the_prs_file_list_once(land, tmp_path, monkeypatch):
    _asis_ci(tmp_path, monkeypatch)
    proc, out, calls, _ = land(as_is=True, status=[_status(ci="SUCCESS", jobs="4")], files=["src/a.py"], main_delta=[])
    assert proc.returncode == 0, out
    assert len([c for c in calls if c.endswith("/files") or "/files " in c]) == 1, calls


def test_a_pr_at_githubs_3000_file_cap_is_brought_forward_never_merged_with_no_run(land, tmp_path, monkeypatch):
    # The list may be cut short: its first 3000 files being prose says nothing of the rest.
    _asis_ci(tmp_path, monkeypatch, noci="docs/*")
    # No generated paths here: with them, the blind generated-file guard
    # decides a cut list before update-branch (#34; tested on its own).
    cfg = tmp_path / "asis.env"
    cfg.write_text("".join(ln for ln in cfg.read_text().splitlines(True) if not ln.startswith("AOS_GENERATED_")))
    many = [f"docs/{i}.md" for i in range(3000)]
    proc, out, calls, _ = land(as_is=True, status=[_status(ci="ABSENT", jobs="n/a"), _status(head=H1, ci="SUCCESS")],
                               files=many)  # fmt: skip
    assert proc.returncode == 0 and "bringing forward: PR #7 changes 3000 or more files" in out, out
    assert "gh pr update-branch 7" in calls and "no CI run needed" not in out, out
    # One rename is one file toward the cap.
    moved = [{"filename": f"docs/n{i}.md", "previous_filename": f"docs/o{i}.md"} for i in range(2999)]
    proc, out, calls, _ = land(as_is=True, status=[_status(ci="ABSENT", jobs="n/a")], files=moved)
    assert proc.returncode == 0 and "no CI run needed" in out, out


def test_a_cut_file_list_is_instrument_for_the_generated_file_guard(land, tmp_path, monkeypatch):
    # The fixture config names generated paths; without AOS_MERGE_ASIS_CI the guard is the list's only reader.
    many = [f"docs/{i}.md" for i in range(3000)]
    proc, out, calls, _ = land(as_is=True, status=AS_IS, files=many, compare="diverged")
    assert proc.returncode == 2 and "3000" in _result(out) and "blind" in _result(out), out
    assert "--bring-forward" not in _result(out), "the bring-forward route runs the same guard"
    assert not [c for c in calls if c.startswith("gh pr merge")], calls
    # A head that holds the base tip needs no merge, so a blind guard passes it.
    proc, out, calls, _ = land(as_is=True, status=AS_IS, files=many, compare="ahead")
    assert proc.returncode == 0, out
    # A repo that names no generated path has no reader of the list to starve.
    fixture = Path(os.environ["AOS_PR_SKILLS_ENV"]).read_text()
    bare = tmp_path / "bare.env"
    bare.write_text("".join(ln for ln in fixture.splitlines(True) if not ln.startswith("AOS_GENERATED_")))
    monkeypatch.setenv("AOS_PR_SKILLS_ENV", str(bare))
    proc, out, calls, _ = land(as_is=True, status=AS_IS, files=many)
    assert proc.returncode == 0, out


def test_a_file_list_in_the_callers_environment_is_never_read(land, tmp_path, monkeypatch):
    _asis_ci(tmp_path, monkeypatch, noci="docs/*")
    monkeypatch.setenv("PR_FILES", "docs/a.md")
    proc, out, calls, _ = land(as_is=True, status=[_status(ci="ABSENT", jobs="n/a"), _status(head=H1, ci="SUCCESS")],
                               files=["src/a.py"])  # fmt: skip
    assert proc.returncode == 0 and "no CI run needed" not in out and "gh pr update-branch 7" in calls, out


def test_with_asis_ci_the_reason_names_each_cause_apart(land, tmp_path, monkeypatch):
    _asis_ci(tmp_path, monkeypatch)
    after_bf = _status(head=H1, ci="SUCCESS")
    proc, out, _, _ = land(as_is=True, status=[_status(ci="SUCCESS", jobs="4"), after_bf], files=["src/a.py"],
                           main_delta=["src/a.py", "tests/gates/test_x.py"])  # fmt: skip
    assert proc.returncode == 0, out
    assert "a file the PR changes: src/a.py" in out, out
    assert "a risk path (tests/gates/*): tests/gates/test_x.py" in out, out
    assert "a file the PR changes: tests/gates" not in out, out


# ── #34: the bring-forward route runs the generated-file guard before update-branch ──
GEN_FILES = ["apps/web/src/generated/views.ts", "apps/web/ui/views/home/board.ts"]


def test_the_bring_forward_route_stops_on_a_generated_path_before_update_branch(land):
    proc, out, calls, _ = land(files=GEN_FILES, compare="diverged", main_delta=BASE_GEN)
    assert proc.returncode == 1, out
    res = _result(out)
    assert "generated path(s) apps/web/src/generated/views.ts" in res and "generated-file rule" in res, res
    assert "No merge, no reopen" in res, res
    assert not [c for c in calls if c.startswith(("gh pr update-branch", "gh pr edit", "verify ", "tag ", "gh pr merge"))], calls
    assert "compare/main..." + H0 in " ".join(calls), calls


def test_the_bring_forward_route_lands_a_generated_path_whose_head_holds_the_base_tip(land):
    proc, out, calls, _ = land(files=GEN_FILES, compare="ahead",
                               update=[{"rc": 0, "out": "✓ PR branch already up-to-date"}],
                               status=[_status(), _status(ci="SUCCESS")])
    assert proc.returncode == 0, out
    assert "gh pr update-branch 7" in calls and f"gh pr merge 7 --merge --match-head-commit {H0}" in calls, calls


def test_a_base_that_moves_after_the_guard_stops_the_text_merge_before_ci(land):
    # The guard read `ahead`, then the base moved and update-branch made a text merge.
    proc, out, calls, _ = land(files=GEN_FILES, compare="ahead", main_delta=BASE_GEN)
    assert proc.returncode == 1, out
    res = _result(out)
    assert "generated path(s)" in res and "update-branch merged main into it as text" in res and H1 in res, res
    assert f"compare/{H0}...{H1}" in " ".join(calls), "the push is judged on what it brought in"
    assert not [c for c in calls if c.startswith(("gh pr edit", "verify ", "tag ", "gh pr merge"))], calls


def test_the_bring_forward_route_without_a_generated_path_never_compares_for_the_guard(land):
    proc, out, calls, _ = land(files=["README.md"], compare="diverged",
                               parents={H1: [H0, "c" * 40]})
    # `diverged` would refuse check_shape's base read; this asserts only the guard's compare is absent.
    assert f"compare/main...{H0}" not in " ".join(calls), calls


# ── #37: the guard reads the signoff head, and the base again before the merge ──
RESUMING = ("no signoff head %s is not the current head — pushed since signoff "
            "(a bring-forward merge is the one exception: prove the parent shape, "
            "then re-read with --exempt-head)" % H0)


def test_resume_over_a_text_merge_of_a_generated_path_stops(land):
    # H1 is a bring-forward text merge above the signoff head H0. It holds the
    # base, so a compare on H1 reads `ahead`; the signoff head does not.
    proc, out, calls, _ = land("--resume", head=H1, files=GEN_FILES,
                               compare={f"main...{H0}": "diverged", "*": "ahead"}, main_delta=BASE_GEN,
                               update=[{"rc": 0, "out": "✓ PR branch already up-to-date"}],
                               status=[_status(ready=RESUMING, head=H1), _status(head=H1),
                                       _status(head=H1, ci="SUCCESS")])
    assert proc.returncode == 1, out
    res = _result(out)
    assert "generated-file rule" in res and f"signoff head {H0}" in res, res
    assert f"compare/main...{H0}" in " ".join(calls), calls
    assert f"compare/main...{H1}" not in " ".join(calls), calls
    assert not [c for c in calls if c.startswith(("gh pr update-branch", "gh pr edit", "tag ", "gh pr merge"))], calls


def test_a_base_that_moves_during_the_ci_wait_stops_before_the_merge(land):
    proc, out, calls, _ = land(files=GEN_FILES, compare={f"main...{H0}": ["ahead", "diverged"]}, main_delta=BASE_GEN,
                               update=[{"rc": 0, "out": "✓ PR branch already up-to-date"}],
                               status=[_status(), _status(ci="SUCCESS")])
    assert proc.returncode == 1, out
    res = _result(out)
    assert "moved past" in res and "nothing merged" in res and "generated-file rule" in res, res
    assert [c for c in calls if c.startswith("gh pr edit")], "the CI run happened first"
    assert not [c for c in calls if c.startswith("gh pr merge")], calls


def test_a_base_that_moves_on_the_as_is_route_stops_before_the_merge(land):
    proc, out, calls, _ = land(as_is=True, status=AS_IS, files=GEN_FILES, compare=["ahead", "behind"],
                               main_delta=BASE_GEN)
    assert proc.returncode == 1, out
    assert "moved past" in _result(out), out
    assert not [c for c in calls if c.startswith("gh pr merge")], calls
    # Still `ahead` at the re-read: it lands.
    proc, out, calls, _ = land(as_is=True, status=AS_IS, files=GEN_FILES, compare=["ahead", "identical"])
    assert proc.returncode == 0, out
    assert len([c for c in calls if f"compare/main...{H0}" in c]) == 2, calls


def test_no_generated_path_in_the_repo_reads_no_file_list(land, tmp_path, monkeypatch):
    # #39: an empty AOS_GENERATED_PATHS returns before the paginated file list.
    fixture = Path(os.environ["AOS_PR_SKILLS_ENV"]).read_text()
    bare = tmp_path / "bare.env"
    bare.write_text("".join(ln for ln in fixture.splitlines(True) if not ln.startswith("AOS_GENERATED_")))
    monkeypatch.setenv("AOS_PR_SKILLS_ENV", str(bare))
    proc, out, calls, _ = land(files=GEN_FILES)
    assert proc.returncode == 0, out
    assert not [c for c in calls if "/pulls/7/files" in c], calls


def test_resume_whose_signoff_head_holds_the_base_rechecks_the_merge_head(land):
    # A resume over a merge from before v0.1.8: the signoff head holds the
    # base, so the guard passes; the re-check before the merge reads H1.
    proc, out, calls, _ = land("--resume", head=H1, files=GEN_FILES,
                               compare={f"main...{H0}": "ahead", f"main...{H1}": "diverged", "*": "ahead"},
                               main_delta=BASE_GEN, update=[{"rc": 0, "out": "✓ PR branch already up-to-date"}],
                               status=[_status(ready=RESUMING, head=H1), _status(head=H1),
                                       _status(head=H1, ci="SUCCESS")])
    assert proc.returncode == 1, out
    assert f"moved past {H1}" in _result(out), out
    assert not [c for c in calls if c.startswith("gh pr merge")], calls
