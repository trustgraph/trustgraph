"""#52: the generated-file guard's narrow rule. A PR that changes a generated
path, on a signoff head that lacks the base tip, stops only when the base
changed a generated path or a generator input since that head's merge base.
The strict rule (the head must hold the base tip) still decides for a PR that
changes a generator input, and for a base list the compare API may have cut."""
from __future__ import annotations

import os
from pathlib import Path

from merge_land_harness import H0, H1, MAIN, _result, _status

AS_IS = [_status()]
GEN_FILES = ["apps/web/src/generated/views.ts", "apps/web/ui/views/home/board.ts"]
# A bring-forward run: the guard reads main...H0, then check_shape reads the
# merge's second parent against main.
BF_COMPARE = {f"main...{H0}": "diverged", f"main...{H1}": "ahead", "*": "ahead"}


def _merged(calls):
    return [c for c in calls if c.startswith("gh pr merge")]


def _inputs(tmp_path, monkeypatch, inputs="tools/gen/*"):
    fixture = Path(os.environ["AOS_PR_SKILLS_ENV"]).read_text()
    cfg = tmp_path / "inputs.env"
    cfg.write_text(fixture + f'AOS_GENERATED_INPUTS="{inputs}"\n')
    monkeypatch.setenv("AOS_PR_SKILLS_ENV", str(cfg))


def test_a_base_that_moved_only_on_other_paths_lands_with_no_re_signoff(land):
    proc, out, calls, _ = land(as_is=True, status=AS_IS, files=GEN_FILES, compare="diverged",
                               main_delta=["README.md", "apps/web/ui/views/home/other.ts"])  # fmt: skip
    assert proc.returncode == 0 and _result(out).startswith("RESULT: LANDED"), out
    assert f"gh pr merge 7 --merge --match-head-commit {H0}" in calls, calls
    assert f"compare/{H0}...main" in " ".join(calls), "the guard lists what the base gained"
    assert "changed no generated path" in out, out


def test_a_base_change_to_any_generated_path_stops_naming_it(land):
    # Not one of the PR's own paths: two outputs can share their sources.
    proc, out, calls, _ = land(as_is=True, status=AS_IS, files=GEN_FILES, compare="diverged",
                               main_delta=["README.md", "services/app-host/templates/t.html"])  # fmt: skip
    assert proc.returncode == 1, out
    res = _result(out)
    assert "generated-file rule" in res and "main changed services/app-host/templates/t.html" in res, res
    assert "README.md" not in res, res
    assert not _merged(calls), calls


def test_a_base_rename_out_of_a_generated_path_stops(land):
    moved = [{"filename": "apps/web/src/views.ts", "previous_filename": "apps/web/src/generated/views.ts"}]
    proc, out, calls, _ = land(as_is=True, status=AS_IS, files=GEN_FILES, compare="diverged", main_delta=moved)
    assert proc.returncode == 1 and "apps/web/src/generated/views.ts" in _result(out), out
    assert not _merged(calls), calls


def test_an_excepted_path_on_the_base_does_not_stop(land):
    # AOS_GENERATED_EXCEPT="*.test.ts" in the fixture config.
    proc, out, calls, _ = land(as_is=True, status=AS_IS, files=GEN_FILES, compare="diverged",
                               main_delta=["apps/web/src/generated/views.unit.test.ts"])  # fmt: skip
    assert proc.returncode == 0, out


def test_a_base_change_to_a_generator_input_stops(land, tmp_path, monkeypatch):
    _inputs(tmp_path, monkeypatch)
    proc, out, calls, _ = land(as_is=True, status=AS_IS, files=GEN_FILES, compare="diverged",
                               main_delta=["tools/gen/views.py"])  # fmt: skip
    assert proc.returncode == 1, out
    assert "tools/gen/views.py (generator input)" in _result(out), out
    assert not _merged(calls), calls


def test_a_pr_that_changes_a_generator_input_keeps_the_strict_rule(land, tmp_path, monkeypatch):
    # Its new generator may read a base change that the old one ignored, so
    # the base's own outputs need not have changed.
    _inputs(tmp_path, monkeypatch)
    proc, out, calls, _ = land(as_is=True, status=AS_IS, files=GEN_FILES + ["tools/gen/views.py"],
                               compare="diverged", main_delta=["README.md"])  # fmt: skip
    assert proc.returncode == 1, out
    assert "changes generator input(s) tools/gen/views.py" in _result(out), out
    assert not _merged(calls), calls
    # On a head that holds the base tip it still lands.
    proc, out, calls, _ = land(as_is=True, status=AS_IS, files=GEN_FILES + ["tools/gen/views.py"], compare="ahead")
    assert proc.returncode == 0, out


def test_a_base_list_at_the_compare_apis_300_file_cap_keeps_the_strict_rule(land):
    many = [f"docs/{i}.md" for i in range(300)]
    proc, out, calls, _ = land(as_is=True, status=AS_IS, files=GEN_FILES, compare="diverged", main_delta=many)
    assert proc.returncode == 1, out
    assert "300 or more files" in _result(out) and "generated-file rule" in _result(out), out
    assert not _merged(calls), calls
    proc, out, calls, _ = land(as_is=True, status=AS_IS, files=GEN_FILES, compare="diverged", main_delta=many[:299])
    assert proc.returncode == 0, out


def test_a_broken_base_list_is_instrument(land):
    proc, out, calls, _ = land(as_is=True, status=AS_IS, files=GEN_FILES, compare="diverged",
                               main_delta={"*": ["README.md"], f"{H0}...main": "FAIL"})  # fmt: skip
    assert proc.returncode == 2, out
    assert not _merged(calls), calls


def test_the_as_is_recheck_passes_a_base_that_moved_on_other_paths(land):
    proc, out, calls, _ = land(as_is=True, status=AS_IS, files=GEN_FILES, compare=["ahead", "behind"],
                               main_delta=["README.md"])  # fmt: skip
    assert proc.returncode == 0, out
    assert "moved past" in out and "on no generated path" in out, out


def test_the_bring_forward_route_lands_a_text_merge_that_brought_in_no_generated_path(land):
    proc, out, calls, _ = land(files=GEN_FILES, compare=BF_COMPARE, main_delta=["README.md"],
                               parents={H1: [H0, MAIN]})  # fmt: skip
    assert proc.returncode == 0 and _result(out).startswith("RESULT: LANDED"), out
    assert "gh pr update-branch 7" in calls, calls
    assert f"compare/{H0}...{H1}" in " ".join(calls), "the push is judged on what it brought in"
    assert f"gh pr merge 7 --merge --match-head-commit {H1}" in calls, calls


def test_a_push_that_brought_in_a_generated_path_stops_after_update_branch(land):
    # The base moved between the guard's read and update-branch.
    delta = {f"{H0}...main": ["README.md"], f"{H0}...{H1}": ["README.md", "apps/admin/src/generated/routes.ts"]}
    proc, out, calls, _ = land(files=GEN_FILES, compare=BF_COMPARE, main_delta=delta)
    assert proc.returncode == 1, out
    res = _result(out)
    assert "update-branch merged main into it as text" in res and "apps/admin/src/generated/routes.ts" in res, res
    assert not [c for c in calls if c.startswith(("gh pr edit", "verify ", "tag ", "gh pr merge"))], calls


def test_a_pr_that_changes_a_generator_input_stops_on_any_push(land, tmp_path, monkeypatch):
    _inputs(tmp_path, monkeypatch)
    proc, out, calls, _ = land(files=GEN_FILES + ["tools/gen/views.py"], compare="ahead", main_delta=["README.md"])
    assert proc.returncode == 1, out
    assert "update-branch merged main into it as text" in _result(out), out
    assert "generator input(s) tools/gen/views.py" in _result(out), out
    assert not _merged(calls), calls


def test_the_recheck_before_the_merge_stops_on_a_late_generated_path(land):
    # The guard and the push pass; the base then gains a generated path
    # during the CI wait. The recheck reads what it gained since H1's merge base.
    delta = {f"{H0}...main": [], f"{H0}...{H1}": ["README.md"], f"{H1}...main": ["apps/admin/src/generated/routes.ts"]}
    compare = dict(BF_COMPARE)
    compare[f"main...{H1}"] = "diverged"
    proc, out, calls, _ = land(files=GEN_FILES, compare=compare, main_delta=delta)
    assert proc.returncode == 1, out
    res = _result(out)
    assert f"moved past {H1}" in res and "apps/admin/src/generated/routes.ts" in res and "nothing merged" in res, res
    assert [c for c in calls if c.startswith("gh pr edit")], "the CI run happened first"
    assert not _merged(calls), calls


def test_a_compare_answer_with_no_file_list_is_instrument(land):
    proc, out, calls, _ = land(as_is=True, status=AS_IS, files=GEN_FILES, compare="diverged", main_delta="NOFILES")
    assert proc.returncode == 2 and "no files list" in _result(out), out
    assert not _merged(calls), calls


def test_the_recheck_keeps_the_strict_rule_for_a_cut_file_list(land):
    # The cut list may hide a generator input, so the narrow rule cannot pass it.
    many = GEN_FILES + [f"docs/{i}.md" for i in range(3000)]
    proc, out, calls, _ = land(as_is=True, status=AS_IS, files=many, compare=["ahead", "behind"],
                               main_delta=["README.md"])  # fmt: skip
    assert proc.returncode == 1, out
    assert "moved past" in _result(out) and "3000+ files" in _result(out), out
    assert not _merged(calls), calls


def test_the_recheck_keeps_the_strict_rule_for_a_pr_that_changes_a_generator_input(land, tmp_path, monkeypatch):
    _inputs(tmp_path, monkeypatch)
    proc, out, calls, _ = land(as_is=True, status=AS_IS, files=GEN_FILES + ["tools/gen/views.py"],
                               compare=["ahead", "behind"], main_delta=["README.md"])  # fmt: skip
    assert proc.returncode == 1, out
    assert "moved past" in _result(out) and "generator input(s) tools/gen/views.py" in _result(out), out
    assert not _merged(calls), calls


RESUMING = ("no signoff head %s is not the current head — pushed since signoff "
            "(a bring-forward merge is the one exception: prove the parent shape, "
            "then re-read with --exempt-head)" % H0)


def test_resume_over_a_text_merge_that_brought_in_no_generated_path_lands(land):
    # H1 is an earlier text merge above the signoff head H0. The guard judges
    # what the base gained since H0's merge base; this run pushes nothing.
    proc, out, calls, _ = land("--resume", head=H1, files=GEN_FILES,
                               compare={f"main...{H0}": "diverged", "*": "ahead"},
                               main_delta={f"{H0}...main": ["README.md", "docs/a.md"]},
                               update=[{"rc": 0, "out": "✓ PR branch already up-to-date"}],
                               status=[_status(ready=RESUMING, head=H1), _status(head=H1),
                                       _status(head=H1, ci="SUCCESS")])  # fmt: skip
    assert proc.returncode == 0 and _result(out).startswith("RESULT: LANDED"), out
    assert f"compare/{H0}...main" in " ".join(calls), calls
    assert f"gh pr merge 7 --merge --match-head-commit {H1}" in calls, calls
